//! `nova-dbg`: the development agent's way into a running nova-server
//! (docs/superpowers/specs/2026-12-15-debug-channel-design.md).
//!
//! - [`Target`]: where the server is, found from its announcement
//!   (`<data dir>/server.json`) or given explicitly.
//! - [`DebugClient`]: the debug channel (`proto/nova_debug.proto`), framed
//!   protobuf over TCP.
//! - JSON both ways in protobuf's JSON mapping with the `.proto` names
//!   (`nova-proto`'s `json` feature): [`to_json`], [`parse_control`],
//!   [`parse_topic_op`], [`parse_topic_kind`].
//!
//! - [`topics::TopicClient`]: the topic channel, raw events.

use std::io::Read;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use nova_proto::control as cp;
use nova_proto::debug as dbg;
use nova_proto::framing;
use nova_proto::topics as tp;
use serde_json::Value;

pub mod topics;

pub use dbg::debug_request::Kind as Request;
pub use dbg::debug_response::Kind as Response;

/// The file a server writes its announcement to, in its data directory.
pub const ANNOUNCEMENT_FILE: &str = "server.json";

/// Where a server is and how to get in.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// The debug channel, `host:port`.
    pub debug: Option<String>,
    /// The topic channel's WebSocket URL.
    pub topics: Option<String>,
    pub token: String,
    /// The whole announcement, when it was read from one.
    pub announcement: Option<Value>,
}

impl Target {
    /// From the announcement's JSON text (the server's stdout line, or
    /// `server.json`): `{"nova_server": {"debug": ..., "topics": ..., "token": ...}}`.
    pub fn from_announcement(text: &str) -> Result<Target> {
        let v: Value = serde_json::from_str(text.trim()).context("the announcement is not JSON")?;
        let s = v.get("nova_server").ok_or_else(|| anyhow!("the announcement has no \"nova_server\" object"))?;
        let text = |key: &str| s.get(key).and_then(Value::as_str).map(str::to_string);
        Ok(Target { debug: text("debug"), topics: text("topics"), token: text("token").unwrap_or_default(), announcement: Some(v) })
    }

    /// Discovery: the announcement in `data_dir` when one is given, then the
    /// explicit `addr`, `token` and `topics` over it. With an explicit
    /// address the data directory is optional.
    pub fn discover(data_dir: Option<&Path>, addr: Option<&str>, token: Option<&str>, topics: Option<&str>) -> Result<Target> {
        let mut target = match data_dir {
            Some(dir) => {
                let path = dir.join(ANNOUNCEMENT_FILE);
                match std::fs::read_to_string(&path) {
                    Ok(text) => Target::from_announcement(&text).with_context(|| format!("reading {}", path.display()))?,
                    Err(e) if addr.is_some() && e.kind() == std::io::ErrorKind::NotFound => Target::empty(),
                    Err(e) => bail!("no server announced in {}: {e} (is nova-server running with that --data-dir?)", path.display()),
                }
            }
            None if addr.is_some() => Target::empty(),
            None => bail!("no server named: give --data-dir DIR (or NOVA_DATA_DIR), or --addr HOST:PORT --token T"),
        };
        if let Some(a) = addr {
            target.debug = Some(a.to_string());
        }
        if let Some(t) = token {
            target.token = t.to_string();
        }
        if let Some(t) = topics {
            target.topics = Some(t.to_string());
        }
        Ok(target)
    }

    fn empty() -> Target {
        Target { debug: None, topics: None, token: String::new(), announcement: None }
    }

    pub fn debug_addr(&self) -> Result<&str> {
        self.debug.as_deref().ok_or_else(|| {
            anyhow!("the server announces no debug channel: start it with development commands on (--dev, --dev-commands or NOVA_DEV_COMMANDS=1)")
        })
    }

    pub fn topics_url(&self) -> Result<&str> {
        self.topics.as_deref().ok_or_else(|| anyhow!("no topic channel known: give --data-dir, or --topics ws://HOST:PORT/topics"))
    }
}

/// A connection on the debug channel, past its handshake.
pub struct DebugClient {
    stream: TcpStream,
    next_id: u32,
    pub welcome: dbg::Welcome,
}

impl DebugClient {
    pub fn connect(addr: &str, token: &str) -> Result<DebugClient> {
        let stream = TcpStream::connect(addr).with_context(|| format!("connecting to the debug channel at {addr}"))?;
        stream.set_nodelay(true)?;
        let mut c = DebugClient { stream, next_id: 1, welcome: dbg::Welcome::default() };
        let hello = Request::Hello(dbg::Hello { protocol: dbg::PROTOCOL, token: token.into(), client: format!("nova-dbg {}", env!("CARGO_PKG_VERSION")) });
        match c.request(hello, Duration::from_secs(10))? {
            Response::Welcome(w) => {
                c.welcome = w;
                Ok(c)
            }
            other => bail!("expected Welcome, got {other:?}"),
        }
    }

    /// Send one request and wait up to `timeout` for its response. An
    /// `error` or `reject` response is an `Err` with the server's message.
    pub fn request(&mut self, kind: Request, timeout: Duration) -> Result<Response> {
        let id = self.next_id;
        self.next_id += 1;
        framing::write(&mut self.stream, &dbg::DebugRequest { id, kind: Some(kind) }).context("writing to the debug channel")?;
        self.stream.set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        loop {
            let resp: dbg::DebugResponse = match framing::read(&mut self.stream) {
                Ok(Some(r)) => r,
                Ok(None) => bail!("the server closed the debug channel"),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    bail!("no answer from the server within {:.1} s", timeout.as_secs_f64())
                }
                Err(e) => return Err(e).context("reading the debug channel"),
            };
            if resp.id != id {
                continue; // an answer to an earlier request that gave up waiting
            }
            return match resp.kind {
                Some(Response::Error(e)) => Err(anyhow!("{e}")),
                Some(Response::Reject(r)) => Err(anyhow!("the server refused the debug connection: {}", r.message)),
                Some(k) => Ok(k),
                None => bail!("an empty response from the server"),
            };
        }
    }
}

/// Any generated type as JSON, in protobuf's mapping with `.proto` names.
pub fn to_json<T: serde::Serialize>(msg: &T) -> Value {
    serde_json::to_value(msg).expect("generated types serialise")
}

/// A `nova.control.Command` from JSON: the op's field name as the key,
/// `{"stage": {}}`, `{"dev_place": {"craft": "probe", "orbit": {...}}}`.
/// Any `id` given is kept; the caller replaces it.
pub fn parse_control(json: &str) -> Result<cp::Command> {
    let c: cp::Command = serde_json::from_str(json).context("not a nova.control.Command")?;
    if c.op.is_none() {
        bail!("the command names no operation (e.g. {{\"stage\": {{}}}})");
    }
    Ok(c)
}

/// A topic-channel `nova.topics.Command` op from JSON, as for
/// [`parse_control`]: `{"set_test_load": {...}}`.
pub fn parse_topic_op(json: &str) -> Result<tp::command::Op> {
    let c: tp::Command = serde_json::from_str(json).context("not a nova.topics.Command op")?;
    c.op.ok_or_else(|| anyhow!("the command names no operation"))
}

/// A topic kind by name, loosely: `TOPIC_KIND_VESSEL_TANKS`,
/// `VESSEL_TANKS`, `vessel_tanks`, `VesselTanks`, `vessel-tanks`, or its
/// number.
pub fn parse_topic_kind(name: &str) -> Result<tp::TopicKind> {
    if let Ok(n) = name.parse::<i32>() {
        return tp::TopicKind::try_from(n).map_err(|_| anyhow!("no topic kind {n}"));
    }
    let squash = |s: &str| s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect::<String>();
    let want = squash(name);
    let want = want.strip_prefix("TOPICKIND").unwrap_or(&want).to_string();
    let kinds: Vec<tp::TopicKind> = (1..256).filter_map(|n| tp::TopicKind::try_from(n).ok()).collect();
    kinds.iter().copied().find(|k| squash(k.as_str_name().trim_start_matches("TOPIC_KIND_")) == want).ok_or_else(|| {
        let names: Vec<_> = kinds.iter().map(|k| k.as_str_name().trim_start_matches("TOPIC_KIND_").to_ascii_lowercase()).collect();
        anyhow!("no topic kind {name:?}; one of: {}", names.join(", "))
    })
}

/// An argument that is the text itself, or `-` for standard input.
pub fn arg_or_stdin(arg: &str) -> Result<String> {
    if arg == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).context("reading standard input")?;
        Ok(s)
    } else {
        Ok(arg.to_string())
    }
}

/// The topic data in a `ServerEvent` JSON object without the bookkeeping
/// (`sub`): what is printed for a topic.
pub fn strip_sub(mut v: Value) -> Value {
    for key in ["data", "absent"] {
        if let Some(o) = v.get_mut(key).and_then(Value::as_object_mut) {
            o.remove("sub");
        }
    }
    v
}

/// A path made absolute against the current directory, for printing.
pub fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cp::command::Op;
    use serde_json::json;

    #[test]
    fn dev_place_with_an_orbit_round_trips_by_proto_names() {
        let text = r#"{"dev_place": {"craft": "probe", "name": "Station",
            "orbit": {"body": 1, "semi_major_axis": 700000, "eccentricity": 0.001, "inclination": 0.1,
                      "lan": 0, "argument_of_periapsis": 0, "mean_anomaly_at_epoch": 1.5, "epoch": 0},
            "activate": true}}"#;
        let c = parse_control(text).unwrap();
        let Some(Op::DevPlace(p)) = &c.op else { panic!("{c:?}") };
        assert_eq!(p.craft, "probe");
        assert!(p.activate);
        let Some(cp::dev_place::Place::Orbit(o)) = &p.place else { panic!("{p:?}") };
        assert_eq!((o.body, o.semi_major_axis, o.mean_anomaly_at_epoch), (1, 700_000.0, 1.5));

        // Back out: the oneof case under its field name, snake_case keys.
        let v = to_json(&c);
        assert_eq!(v["dev_place"]["orbit"]["semi_major_axis"], json!(700000.0));
        assert_eq!(v["dev_place"]["craft"], json!("probe"));
        let again: cp::Command = serde_json::from_value(v).unwrap();
        assert_eq!(again, c);
    }

    #[test]
    fn an_empty_message_op_parses() {
        let c = parse_control(r#"{"stage": {}}"#).unwrap();
        assert_eq!(c.op, Some(Op::Stage(cp::Stage {})));
        // Defaults are printed: a debugging tool shows 0 and false.
        assert_eq!(to_json(&c), json!({"id": 0, "stage": {}}));
    }

    #[test]
    fn enums_are_names_and_unknown_fields_are_refused() {
        let c = parse_control(r#"{"request_scene": {"scene": "SCENE_FLIGHT"}}"#).unwrap();
        assert_eq!(c.op, Some(Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 })));
        assert_eq!(to_json(&c)["request_scene"]["scene"], json!("SCENE_FLIGHT"));
        // A misspelt field or no operation must not pass silently.
        assert!(parse_control(r#"{"stage": {}, "stagee": 1}"#).is_err());
        assert!(parse_control(r#"{}"#).is_err());
        let r = cp::CommandResult { id: 3, status: cp::Status::Refused as i32, message: "no".into(), ..Default::default() };
        assert_eq!(to_json(&r)["status"], json!("STATUS_REFUSED"));
    }

    #[test]
    fn topic_kinds_by_any_spelling() {
        for name in ["TOPIC_KIND_VESSEL_TANKS", "VESSEL_TANKS", "vessel_tanks", "VesselTanks", "vessel-tanks", "21"] {
            assert_eq!(parse_topic_kind(name).unwrap(), tp::TopicKind::VesselTanks, "{name}");
        }
        assert_eq!(parse_topic_kind("clock").unwrap(), tp::TopicKind::Clock);
        assert!(parse_topic_kind("nonsense").unwrap_err().to_string().contains("vessel_orbit"));
    }

    #[test]
    fn discovery_reads_the_announcement_and_explicit_values_win() {
        let dir = std::env::temp_dir().join(format!("nova-dbg-discovery-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(ANNOUNCEMENT_FILE),
            r#"{"nova_server":{"control":"127.0.0.1:1","topics":"ws://127.0.0.1:2/topics","debug":"127.0.0.1:3","token":"abc","pid":7}}"#,
        )
        .unwrap();
        let t = Target::discover(Some(&dir), None, None, None).unwrap();
        assert_eq!((t.debug.as_deref(), t.topics.as_deref(), t.token.as_str()), (Some("127.0.0.1:3"), Some("ws://127.0.0.1:2/topics"), "abc"));
        assert_eq!(t.announcement.unwrap()["nova_server"]["pid"], json!(7));

        let t = Target::discover(Some(&dir), Some("10.0.0.1:9"), Some("xyz"), None).unwrap();
        assert_eq!((t.debug.as_deref(), t.token.as_str(), t.topics.as_deref()), (Some("10.0.0.1:9"), "xyz", Some("ws://127.0.0.1:2/topics")));

        // An explicit address needs no announcement; without either, an error.
        let empty = dir.join("none");
        let t = Target::discover(Some(&empty), Some("h:1"), None, None).unwrap();
        assert_eq!((t.debug.as_deref(), t.token.as_str(), t.topics), (Some("h:1"), "", None));
        assert!(Target::discover(Some(&empty), None, None, None).unwrap_err().to_string().contains("no server announced"));
        assert!(Target::discover(None, None, None, None).is_err());

        // A server without development commands announces no debug channel.
        std::fs::write(dir.join(ANNOUNCEMENT_FILE), r#"{"nova_server":{"topics":"ws://h:2/topics","token":""}}"#).unwrap();
        let t = Target::discover(Some(&dir), None, None, None).unwrap();
        assert!(t.debug_addr().unwrap_err().to_string().contains("development commands"));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(Target::from_announcement("not json").is_err());
    }
}
