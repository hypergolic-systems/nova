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

/// A frame that would have been at `_ut`: the server's clock is its own now
/// (architecture §6); the scripted client's frame loop is rewritten for it
/// in Task 11.
fn frame(seq: u64, epoch: u32, _ut: f64) -> cp::client_to_server::Kind {
    cp::client_to_server::Kind::Frame(cp::FrameInput { seq, epoch, ..Default::default() })
}

fn expect_frame(conn: &mut Connection) -> cp::FrameOutput {
    loop {
        if let Some(cp::server_to_client::Kind::Frame(f)) = conn.recv().unwrap().kind {
            return f;
        }
    }
}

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
    conn.send(frame(1, 1, 0.0)).unwrap();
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
#[ignore = "Task 11"]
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
    let epoch = 2; // NewGame replaced the initial world

    // A frame from a timeline that no longer exists: answered stale, ignored.
    conn.send(frame(1, epoch - 1, 1.0e9)).unwrap();
    let out = expect_frame(&mut conn);
    assert!(out.stale && out.seq == 1 && out.epoch == epoch && out.simulated_through_ut == 0.0);

    // Not-a-number and backwards UT: the world does not move.
    conn.send(frame(2, epoch, 10.0)).unwrap();
    assert_eq!(expect_frame(&mut conn).simulated_through_ut, 10.0);
    for (seq, ut) in [(3, f64::NAN), (4, f64::INFINITY), (5, 5.0), (6, -1.0)] {
        conn.send(frame(seq, epoch, ut)).unwrap();
        let out = expect_frame(&mut conn);
        assert_eq!((out.seq, out.simulated_through_ut), (seq, 10.0), "UT {ut}");
    }

    // Unknown vessels and parts, non-finite numbers, impossible structure.
    let nan = Some(cp::Vec3d { x: f64::NAN, y: 0.0, z: 0.0 });
    let events: Vec<cp::event::Kind> = vec![
        cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: 999, part: 1 }),
        cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: v, part: 999 }),
        // The root part, with the whole vessel hanging from it: the server
        // does not decide what becomes of the rest (part ids start at 1).
        cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: v, part: 1 }),
        cp::event::Kind::VesselSplit(cp::VesselSplit { vessel: v, new_vessels: vec![] }),
        cp::event::Kind::VesselSplit(cp::VesselSplit {
            vessel: v,
            new_vessels: vec![cp::PartSet { parts: vec![1, 1, 999], kinematics: None }],
        }),
        cp::event::Kind::VesselsDocked(cp::VesselsDocked { a: v, port_a: 1, b: v, port_b: 2 }),
        cp::event::Kind::VesselsDocked(cp::VesselsDocked { a: v, port_a: 1, b: 77, port_b: 2 }),
        cp::event::Kind::OnRails(cp::OnRails { vessel: v, ..Default::default() }),
        cp::event::Kind::OnRails(cp::OnRails {
            vessel: v,
            kinematics: Some(cp::Kinematics { body: 1, position: nan, velocity: nan, ..Default::default() }),
            ..Default::default()
        }),
        cp::event::Kind::OffRails(cp::OffRails { vessel: 0 }),
        cp::event::Kind::SituationChanged(cp::SituationChanged { vessel: v, situation: 99 }),
        cp::event::Kind::VesselDestroyed(cp::VesselDestroyed { vessel: 4_000_000_000 }),
        cp::event::Kind::CrewEva(Default::default()),
    ];
    let n = events.len();
    let mut input = cp::FrameInput { seq: 7, epoch, ..Default::default() };
    input.events = events.into_iter().map(|k| cp::Event { kind: Some(k) }).collect();
    input.events.push(cp::Event { kind: None });
    input.vessels = vec![
        cp::VesselInput { vessel: 12345, ..Default::default() },
        cp::VesselInput {
            vessel: v,
            kinematics: Some(cp::Kinematics { position: nan, ..Default::default() }),
            packed: false,
            poses: vec![
                cp::PartPose { part: 1, position: nan, rotation: None },
                cp::PartPose { part: 999, position: Some(cp::Vec3d::default()), rotation: Some(cp::Quatd::default()) },
            ],
        },
    ];
    input.applied = u64::MAX;
    input.controls = Some(cp::Controls { vessel: v, throttle: f64::NAN, ..Default::default() });
    input.snapshots = vec![cp::Snapshot { id: 424242, vessels: vec![cp::VesselSnapshot { vessel: 9, ..Default::default() }] }];
    conn.send(cp::client_to_server::Kind::Frame(input)).unwrap();
    let out = expect_frame(&mut conn);
    assert_eq!(out.event_results.len(), n + 1, "one result per event, in order");
    for (i, r) in out.event_results.iter().enumerate() {
        assert_ne!(r.status, cp::Status::Ok as i32, "event {i} should have been refused");
        assert!(!r.message.is_empty());
    }
    assert_eq!(out.event_results[n - 1].status, cp::Status::Unimplemented as i32, "crew events");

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
        (cp::command::Op::OpenCraft(cp::OpenCraft { name: "../../etc/passwd".into() }), cp::Status::Unavailable),
    ] {
        let r = send_command(&mut conn, 11, Some(op.clone()));
        assert_eq!(r.status, status as i32, "{op:?}: {}", r.message);
    }

    // After all that the world is what it was: one intact vessel at UT 11.
    conn.send(frame(8, epoch, 12.0)).unwrap();
    assert_eq!(expect_frame(&mut conn).simulated_through_ut, 12.0);
    drop(conn);
    let mut c = server.client();
    assert_eq!(c.vessels.keys().copied().collect::<Vec<_>>(), vec![v], "the world survived, and a reconnect is told about it");
    assert_eq!(c.vessels[&v].parts.len(), 8);
    assert_eq!(c.ut, 12.0);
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
#[ignore = "Task 11"]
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
    assert!(!ui.clock.unwrap().paused);
    let ut = c.ut;
    let (position, parts) = (c.vessels[&v].position, c.vessels[&v].parts.len());
    drop(c);

    // Wait until the server has noticed.
    for _ in 0..200 {
        ui.sync().unwrap();
        if ui.clock.unwrap().paused {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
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
    assert!(!ui.clock.unwrap().paused);
    assert!(ui.amount(v, "RP-1", c.ut) < rp1);
}
