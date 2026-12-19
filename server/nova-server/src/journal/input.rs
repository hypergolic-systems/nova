//! The core's inputs as journal records (`nova.journal.Input`).

use super::pj;
use crate::core::Input;
use pj::input::Kind;

/// `input`, given to the core at server time `now`, as a record. `conn` is
/// the input's connection, 0 for `Tick` and `Realtime`.
pub fn input_to_proto(now: f64, input: &Input) -> pj::Input {
    let empty = pj::Empty {};
    let (conn, kind) = match input {
        Input::ControlOpened(c) => (*c, Kind::ControlOpened(empty)),
        Input::Control(c, m) => (*c, Kind::Control(m.clone())),
        Input::ControlClosed(c) => (*c, Kind::ControlClosed(empty)),
        Input::TopicOpened(c) => (*c, Kind::TopicOpened(empty)),
        Input::Topic(c, m) => (*c, Kind::Topic(m.clone())),
        Input::TopicClosed(c) => (*c, Kind::TopicClosed(empty)),
        Input::DebugOpened(c) => (*c, Kind::DebugOpened(empty)),
        Input::Debug(c, m) => (*c, Kind::Debug(m.clone())),
        Input::DebugClosed(c) => (*c, Kind::DebugClosed(empty)),
        Input::Tick => (0, Kind::Tick(empty)),
        Input::Realtime(p) => (0, Kind::Realtime(p.clone())),
    };
    pj::Input { now, conn, kind: Some(kind) }
}

/// A record back as the server time and the input it was given at. A
/// record with no kind (or one this build does not know) is an error.
pub fn input_from_proto(r: &pj::Input) -> Result<(f64, Input), String> {
    let c = r.conn;
    let input = match &r.kind {
        Some(Kind::ControlOpened(_)) => Input::ControlOpened(c),
        Some(Kind::Control(m)) => Input::Control(c, m.clone()),
        Some(Kind::ControlClosed(_)) => Input::ControlClosed(c),
        Some(Kind::TopicOpened(_)) => Input::TopicOpened(c),
        Some(Kind::Topic(m)) => Input::Topic(c, m.clone()),
        Some(Kind::TopicClosed(_)) => Input::TopicClosed(c),
        Some(Kind::DebugOpened(_)) => Input::DebugOpened(c),
        Some(Kind::Debug(m)) => Input::Debug(c, m.clone()),
        Some(Kind::DebugClosed(_)) => Input::DebugClosed(c),
        Some(Kind::Tick(_)) => Input::Tick,
        Some(Kind::Realtime(p)) => Input::Realtime(p.clone()),
        None => return Err(format!("an input record at {} has no kind", r.now)),
    };
    Ok((r.now, input))
}

/// A load kind's name in a journal's file name.
pub fn kind_name(k: pj::LoadKind) -> &'static str {
    match k {
        pj::LoadKind::Unspecified => "unspecified",
        pj::LoadKind::NewGame => "new-game",
        pj::LoadKind::Resume => "resume",
        pj::LoadKind::Load => "load",
        pj::LoadKind::Quickload => "quickload",
        pj::LoadKind::RevertLaunch => "revert-launch",
        pj::LoadKind::RevertEditor => "revert-editor",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_proto::{control as cp, debug as dp, realtime as rp, topics as tp};

    fn quad(face: u32, x: u32) -> cp::TerrainQuad {
        cp::TerrainQuad {
            key: Some(cp::QuadKey { face, level: 9, x, y: 3 }),
            vertices: vec![
                cp::Vec3d { x: 1.0, y: 2.0, z: 3.0 },
                cp::Vec3d { x: 4.5, y: -6.0, z: 7.25 },
                cp::Vec3d { x: 0.0, y: 1e6, z: -1e-6 },
            ],
            triangles: vec![0, 1, 2],
        }
    }

    fn every_input() -> Vec<Input> {
        let quads = cp::ClientToServer {
            kind: Some(cp::client_to_server::Kind::Command(cp::Command {
                id: 7,
                op: Some(cp::command::Op::TerrainQuads(cp::TerrainQuads {
                    request_id: 3,
                    body: 1,
                    quads: vec![quad(2, 10), quad(5, 11)],
                })),
            })),
        };
        let realtime = rp::ClientPacket {
            session_key: 0xdead_beef_0123_4567,
            epoch: 4,
            samples: vec![rp::ControlSample {
                tick: 1234,
                pitch: 0.5,
                yaw: -0.25,
                roll: 1.0,
                x: 0.0,
                y: -1.0,
                z: 0.125,
                throttle: 0.75,
                vessel: 2,
            }],
            client_time: 99.5,
        };
        let inspect = dp::DebugRequest {
            id: 5,
            kind: Some(dp::debug_request::Kind::Inspect(dp::Inspect { root: "vessel".into(), id: 3 })),
        };
        let topic = tp::ClientMessage {
            kind: Some(tp::client_message::Kind::Subscribe(tp::Subscribe {
                sub: 9,
                topic: Some(tp::TopicRef { kind: tp::TopicKind::VesselTanks as i32, id: 1 }),
            })),
        };
        vec![
            Input::ControlOpened(1),
            Input::Control(1, quads),
            Input::ControlClosed(1),
            Input::TopicOpened(2),
            Input::Topic(2, topic),
            Input::TopicClosed(2),
            Input::DebugOpened(3),
            Input::Debug(3, inspect),
            Input::DebugClosed(3),
            Input::Tick,
            Input::Realtime(realtime),
        ]
    }

    #[test]
    fn every_input_round_trips() {
        for (k, input) in every_input().into_iter().enumerate() {
            let now = 12.5 + k as f64 * 0.02;
            let record = input_to_proto(now, &input);
            let (back_now, back) = input_from_proto(&record).expect("decodes");
            assert_eq!(back_now.to_bits(), now.to_bits(), "{input:?}");
            assert_eq!(format!("{back:?}"), format!("{input:?}"));
        }
    }

    #[test]
    fn unknown_kind_is_an_error() {
        let record = pj::Input { now: 1.0, conn: 4, kind: None };
        assert!(input_from_proto(&record).is_err());
    }

    #[test]
    fn kind_names_are_the_file_names() {
        assert_eq!(kind_name(pj::LoadKind::NewGame), "new-game");
        assert_eq!(kind_name(pj::LoadKind::Resume), "resume");
        assert_eq!(kind_name(pj::LoadKind::Load), "load");
        assert_eq!(kind_name(pj::LoadKind::Quickload), "quickload");
        assert_eq!(kind_name(pj::LoadKind::RevertLaunch), "revert-launch");
        assert_eq!(kind_name(pj::LoadKind::RevertEditor), "revert-editor");
    }
}
