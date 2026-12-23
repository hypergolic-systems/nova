//! A misbehaving peer must not take the server down, and must not disturb
//! anyone else. Each test abuses a real server process and then checks that
//! it still serves a well-behaved client.

mod common;

use common::TestServer;
use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_scripted_client::control::Connection;
use nova_scripted_client::topics::{Handshake, TopicState};
use nova_scripted_client::TopicProbe;
use prost::Message as _;
use tp::TopicKind;

fn expect_result(conn: &mut Connection) -> cp::CommandResult {
    loop {
        if let Some(cp::server_to_client::Kind::Result(r)) = conn.recv().unwrap().kind {
            return r;
        }
    }
}

/// The server is alive and a normal session works.
fn assert_serving(server: &TestServer) {
    let mut c = server.client();
    c.new_game().unwrap();
    let v = c.launch("probe").unwrap();
    c.run_for(0.1).unwrap();
    assert!(c.mass(&c.vessels[&v]).is_some());
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    assert!(ui.vessels.contains_key(&v));
}

#[test]
fn control_channel_survives_garbage_and_protocol_violations() {
    let server = TestServer::start(&[]);
    let a = server.process.announcement.clone();

    // Bytes that are not a frame; a length prefix far over the limit; a
    // well-framed message that is not protobuf; an empty envelope.
    for bytes in [
        b"GET / HTTP/1.1\r\n\r\n".to_vec(),
        vec![0xff, 0xff, 0xff, 0x7f, 1, 2, 3],
        vec![3, 0, 0, 0, 0xff, 0xff, 0xff],
        vec![0, 0, 0, 0],
        vec![1],
    ] {
        let mut conn = Connection::open(&a.control).unwrap();
        conn.send_raw(&bytes).unwrap();
        drop(conn);
    }
    // Closed on the spot for these (the others are closed when they hang up).
    for bytes in [vec![0xff, 0xff, 0xff, 0x7f], vec![3, 0, 0, 0, 0xff, 0xff, 0xff], vec![0, 0, 0, 0]] {
        let mut conn = Connection::open(&a.control).unwrap();
        conn.send_raw(&bytes).unwrap();
        assert!(conn.recv_or_eof().unwrap().is_none(), "the server hung up on {bytes:?}");
    }

    // A message before Hello.
    let mut conn = Connection::open(&a.control).unwrap();
    conn.send(cp::client_to_server::Kind::Command(cp::Command { id: 1, op: Some(cp::command::Op::Stage(cp::Stage {})) })).unwrap();
    assert!(conn.recv_or_eof().unwrap().is_none());

    // Wrong token, wrong protocol: a Reject that says why, then closed.
    let mut conn = Connection::open(&a.control).unwrap();
    let reject = conn.hello(cp::PROTOCOL, "not-the-token", "").unwrap().unwrap_err();
    assert_eq!(reject.reason, cp::RejectReason::BadToken as i32);
    assert!(conn.recv_or_eof().unwrap().is_none());
    let mut conn = Connection::open(&a.control).unwrap();
    let reject = conn.hello(cp::PROTOCOL + 1, &a.token, "").unwrap().unwrap_err();
    assert_eq!(reject.reason, cp::RejectReason::ProtocolMismatch as i32);
    assert_eq!(reject.protocol, cp::PROTOCOL);
    assert!(reject.message.contains("Reinstall"), "a message for the player: {}", reject.message);
    // A different build of the mod.
    let mut conn = Connection::open(&a.control).unwrap();
    let reject = conn.hello(cp::PROTOCOL, &a.token, "some-other-build").unwrap().unwrap_err();
    assert_eq!(reject.reason, cp::RejectReason::BuildMismatch as i32);

    assert_serving(&server);
}

/// A message in pieces of `bytes`, as the client's outbox sends a large one
/// (nova_control.proto, Piece).
fn pieces(lane: u32, msg: cp::client_to_server::Kind, bytes: usize) -> Vec<cp::client_to_server::Kind> {
    let whole = cp::ClientToServer { kind: Some(msg) }.encode_to_vec();
    let size = whole.len() as u32;
    whole.chunks(bytes).enumerate().map(|(i, c)| cp::client_to_server::Kind::Piece(cp::Piece { lane, index: i as u32, size, data: c.to_vec() })).collect()
}

/// nova_control.proto, "What may overtake what": a large message comes in
/// pieces, and commands between them are answered as they come, before it.
/// Pieces out of place close the connection, and a connection that ends in
/// the middle of a message takes nothing else with it: the next is served,
/// and what it sends in the same lane starts afresh.
#[test]
fn a_command_goes_between_the_pieces_of_an_upload() {
    let server = TestServer::start(&[]);
    let a = server.process.announcement.clone();
    // A connection dropped is gone once the server has seen it close, and
    // until then the next is answered that another client is connected.
    let hello = || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let mut conn = Connection::open(&a.control).unwrap();
            match conn.hello(cp::PROTOCOL, &a.token, "").unwrap() {
                Ok(_) => return conn,
                Err(r) if r.reason == cp::RejectReason::Busy as i32 && std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(r) => panic!("rejected: {}", r.message),
            }
        }
    };
    let command = |id: u32, op: cp::command::Op| cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) });
    // A command of several megabytes, which the server answers (there is no
    // such site) once it has the whole.
    let upload = || pieces(3, command(1, cp::command::Op::Scenery(cp::Scenery { site: "Nowhere".into(), facilities: "x".repeat(7_500_000), ..Default::default() })), 4096);

    // Cut off in the middle.
    let mut conn = hello();
    for p in upload().into_iter().take(900) {
        conn.send(p).unwrap();
    }
    drop(conn);

    let mut conn = hello();
    let all = upload();
    let half = all.len() / 2;
    for p in &all[..half] {
        conn.send(p.clone()).unwrap();
    }
    conn.send(command(2, cp::command::Op::SetSas(cp::SetSas { vessel: 99, on: true }))).unwrap();
    let r = expect_result(&mut conn);
    assert_eq!((r.id, r.status), (2, cp::Status::UnknownTarget as i32), "answered in the middle of the upload: {}", r.message);
    for p in &all[half..] {
        conn.send(p.clone()).unwrap();
    }
    let r = expect_result(&mut conn);
    assert_eq!((r.id, r.status), (1, cp::Status::UnknownTarget as i32), "{}", r.message);

    // One missing, one twice, one in no lane, a message over the limit.
    let small = || pieces(0, command(3, cp::command::Op::Scenery(cp::Scenery { site: "x".repeat(300), ..Default::default() })), 100);
    let piece = |p: cp::Piece| cp::client_to_server::Kind::Piece(p);
    let (missing, twice) = (vec![small()[0].clone(), small()[2].clone()], vec![small()[0].clone(), small()[0].clone()]);
    let nowhere = vec![piece(cp::Piece { lane: 4, index: 0, size: 2, data: vec![0] })];
    let huge = vec![piece(cp::Piece { lane: 0, index: 0, size: 16 * 1024 * 1024 + 1, data: vec![0] })];
    drop(conn);
    for (what, bad) in [("a piece missing", missing), ("a piece twice", twice), ("no such lane", nowhere), ("over 16 MiB", huge)] {
        let mut conn = hello();
        for p in bad {
            conn.send(p).unwrap();
        }
        // What it said before the bad piece, then the end.
        while let Some(m) = conn.recv_or_eof().unwrap_or_else(|e| panic!("{what}: the server did not hang up: {e}")) {
            assert!(!matches!(m.kind, Some(cp::server_to_client::Kind::Result(_))), "{what}: obeyed");
        }
    }
    assert_serving(&server);
}

#[test]
fn a_second_control_client_is_refused_without_disturbing_the_first() {
    let server = TestServer::start(&[]);
    let a = server.process.announcement.clone();
    let mut first = server.client();
    first.new_game().unwrap();
    let v = first.launch("two-stage").unwrap();
    first.run_for(0.2).unwrap();

    let mut second = Connection::open(&a.control).unwrap();
    let reject = second.hello(cp::PROTOCOL, &a.token, "").unwrap().unwrap_err();
    assert_eq!(reject.reason, cp::RejectReason::Busy as i32);
    assert!(second.recv_or_eof().unwrap().is_none());

    first.run_for(0.2).unwrap();
    assert!(first.vessels.contains_key(&v));
    assert!(server.process.log_text().contains("another KSP client is connected"));
}

#[test]
fn nonsense_inside_valid_messages_is_answered_not_obeyed() {
    let server = TestServer::start(&[]);
    let a = server.process.announcement.clone();
    let (mut conn, _) = Connection::connect(&a.control, &a.token, "").unwrap();
    let send_command = |conn: &mut Connection, id: u32, op: Option<cp::command::Op>| {
        conn.send(cp::client_to_server::Kind::Command(cp::Command { id, op })).unwrap();
        expect_result(conn)
    };
    assert_eq!(send_command(&mut conn, 1, Some(cp::command::Op::NewGame(Default::default()))).status, cp::Status::Ok as i32);
    let launch = cp::Launch { craft: "two-stage".into(), site: "LaunchPad".into(), crew: vec![] };
    let v = send_command(&mut conn, 2, Some(cp::command::Op::Launch(launch))).vessel;
    assert_ne!(v, 0);

    // Commands: no operation, unknown targets, bad names, nothing to revert to
    // beyond the launch, editor operations.
    assert_eq!(send_command(&mut conn, 10, None).status, cp::Status::InvalidArgument as i32);
    for (op, status) in [
        (cp::command::Op::SwitchTo(cp::SwitchTo { vessel: 999 }), cp::Status::UnknownTarget),
        (cp::command::Op::Recover(cp::Recover { vessel: 999 }), cp::Status::UnknownTarget),
        (cp::command::Op::Launch(cp::Launch { craft: "no-such-craft".into(), ..Default::default() }), cp::Status::UnknownTarget),
        (cp::command::Op::LoadGame(cp::LoadGame { name: "../../etc/passwd".into() }), cp::Status::InvalidArgument),
        (cp::command::Op::LoadGame(cp::LoadGame { name: "never saved".into() }), cp::Status::Unavailable),
        (cp::command::Op::SaveAs(cp::SaveAs { name: "a/b".into() }), cp::Status::InvalidArgument),
        (cp::command::Op::Quickload(cp::Quickload {}), cp::Status::Unavailable),
        (cp::command::Op::RequestScene(cp::RequestScene { scene: 42 }), cp::Status::InvalidArgument),
        (cp::command::Op::Undo(cp::Undo {}), cp::Status::Unavailable),
        (cp::command::Op::CrewEva(Default::default()), cp::Status::Unimplemented),
        (cp::command::Op::OpenCraft(cp::OpenCraft { name: "../../etc/passwd".into() }), cp::Status::Unavailable),
    ] {
        let r = send_command(&mut conn, 11, Some(op.clone()));
        assert_eq!(r.status, status as i32, "{op:?}: {}", r.message);
    }

    // After all that the world is what it was: one intact vessel.
    drop(conn);
    let mut c = server.client();
    assert_eq!(c.vessels.keys().copied().collect::<Vec<_>>(), vec![v], "the world survived, and a reconnect is told about it");
    assert_eq!(c.vessels[&v].parts.len(), 8);
    c.run_for(0.1).unwrap();
    assert!(!server.process.log_text().contains("panic"));
}

#[test]
fn topic_channel_rejects_bad_handshakes_and_closes_on_protocol_errors() {
    let server = TestServer::start(&[]);
    let a = server.process.announcement.clone();

    // Token and protocol version.
    match TopicProbe::handshake(&a.topics, "wrong", tp::PROTOCOL, None).unwrap() {
        Handshake::Reject(r) => assert_eq!(r.reason, tp::RejectReason::BadToken as i32),
        Handshake::Welcome(_) => panic!("a wrong token was welcomed"),
    }
    match TopicProbe::handshake(&a.topics, &a.token, tp::PROTOCOL + 7, None).unwrap() {
        Handshake::Reject(r) => {
            assert_eq!(r.reason, tp::RejectReason::ProtocolMismatch as i32);
            assert_eq!(r.protocol, tp::PROTOCOL);
        }
        Handshake::Welcome(_) => panic!("a wrong protocol was welcomed"),
    }

    // Origin: a page from elsewhere is refused at the HTTP handshake, before
    // any protocol message; a page served from this machine is not.
    let foreign = TopicProbe::handshake(&a.topics, &a.token, tp::PROTOCOL, Some("https://example.com"));
    assert!(foreign.err().is_some_and(|e| e.to_string().contains("403")), "expected HTTP 403");
    assert!(matches!(
        TopicProbe::handshake(&a.topics, &a.token, tp::PROTOCOL, Some("http://localhost:5173")).unwrap(),
        Handshake::Welcome(_)
    ));
    // Only /topics is a WebSocket endpoint.
    let elsewhere = a.topics.replace("/topics", "/other");
    assert!(TopicProbe::handshake(&elsewhere, &a.token, tp::PROTOCOL, None).err().is_some_and(|e| e.to_string().contains("404")));

    // Protocol errors after a good handshake close that connection.
    let violations: Vec<(&str, tungstenite::Message)> = vec![
        ("a text message", tungstenite::Message::Text("hello".into())),
        ("bytes that are not a ClientMessage", tungstenite::Message::Binary(vec![0xff, 0xff, 0xff].into())),
        ("an empty envelope", tungstenite::Message::Binary(Vec::new().into())),
        (
            "subscription id 0",
            tungstenite::Message::Binary(
                tp::ClientMessage {
                    kind: Some(tp::client_message::Kind::Subscribe(tp::Subscribe {
                        sub: 0,
                        topic: Some(tp::TopicRef { kind: TopicKind::Clock as i32, id: 0 }),
                    })),
                }
                .encode_to_vec()
                .into(),
            ),
        ),
        (
            "a second Hello",
            tungstenite::Message::Binary(
                tp::ClientMessage { kind: Some(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, ..Default::default() })) }
                    .encode_to_vec()
                    .into(),
            ),
        ),
    ];
    let mut bystander = server.probe();
    bystander.subscribe(TopicKind::Clock, 0).unwrap();
    for (what, message) in violations {
        let mut probe = server.probe();
        probe.socket().send(message).unwrap();
        assert!(probe.closed_by_server(), "{what} should close the connection");
    }
    bystander.sync().unwrap();

    // Things that are merely wrong get an answer.
    let mut ui = server.probe();
    ui.subscribe(TopicKind::VesselTanks, 31337).unwrap();
    assert!(matches!(ui.states[&(TopicKind::VesselTanks, 31337)], TopicState::Absent { reason, .. } if reason == tp::AbsentReason::Unknown as i32));
    ui.subscribe(TopicKind::Unspecified, 0).unwrap();
    assert!(matches!(ui.states[&(TopicKind::Unspecified, 0)], TopicState::Absent { .. }));
    for (op, status) in [
        (tp::command::Op::SetTankCooling(tp::SetTankCooling { part: 999, tank: 0, stage: 1 }), tp::CommandStatus::UnknownTarget),
        (tp::command::Op::Quickload(tp::Quickload {}), tp::CommandStatus::Unavailable),
        (tp::command::Op::RevertToLaunch(tp::RevertToLaunch {}), tp::CommandStatus::Unavailable),
        (tp::command::Op::RevertToEditor(tp::RevertToEditor {}), tp::CommandStatus::Unavailable),
        (tp::command::Op::LoadGame(tp::LoadGame { name: "..".into() }), tp::CommandStatus::InvalidArgument),
        (tp::command::Op::SwitchVessel(tp::SwitchVessel { vessel: 5 }), tp::CommandStatus::UnknownTarget),
    ] {
        let (r, _) = ui.command(op.clone()).unwrap();
        assert_eq!(r.status, status as i32, "{op:?}: {}", r.message);
    }

    assert_serving(&server);
    assert!(!server.process.log_text().contains("panic"));
}

/// KSP crashing mid-flight loses nothing the server owns.
#[test]
fn the_world_survives_the_control_client_vanishing_and_the_ui_sees_time_stop() {
    let server = TestServer::start(&["--linger-secs", "30"]);
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Clock, 0).unwrap();
    assert!(ui.clock.unwrap().paused, "no KSP, no time");

    let mut c = server.client();
    c.new_game().unwrap();
    let v = c.launch("two-stage").unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(5.0).unwrap();
    ui.subscribe(TopicKind::VesselTanks, v).unwrap();
    ui.sync().unwrap();
    let ut = c.ut;
    assert_eq!(ui.clock.unwrap().ut, ut, "time went on with KSP");
    let (position, parts) = (c.vessels[&v].position, c.vessels[&v].parts.len());
    drop(c);

    // Wait until the server has noticed.
    ui.wait_clock_restated().unwrap();
    let clock = ui.clock.unwrap();
    assert!(clock.paused && clock.ut == ut, "{clock:?}");
    let rp1 = ui.amount(v, "RP-1", ut);
    assert!(rp1 < 1350.0 && rp1 > 0.0);

    // A new client is told the world as it was left, on the same timeline.
    let mut c = server.client();
    assert_eq!(c.ut, ut);
    assert_eq!(c.vessels[&v].position, position);
    assert_eq!(c.vessels[&v].parts.len(), parts);
    assert_eq!(c.throttle, 1.0);
    c.step().unwrap();
    assert_eq!(c.thrust(&c.vessels[&v]), 200_000.0, "still burning");
    c.run_for(1.0).unwrap();
    ui.sync().unwrap();
    assert_eq!(ui.clock.unwrap().ut, c.ut, "time goes on");
    assert!(ui.amount(v, "RP-1", c.ut) < rp1);
}
