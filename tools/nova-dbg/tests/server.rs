//! `nova-dbg` against a real `nova-server` with development commands on:
//! discovery from the data directory, `status`, `inspect world`, `control`
//! (DevPlace) and `topic`, each through the binary as an agent runs it.
//!
//! Needs `target/debug/nova-server` (`cargo build -p nova-server`); skipped
//! without it.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

fn server_bin() -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/nova-server");
    p.exists().then_some(p)
}

/// A server on free ports, its data in a directory of its own. Killed on drop.
struct Server {
    child: Child,
    data: PathBuf,
}

impl Server {
    fn start(bin: &Path, name: &str) -> Server {
        let data = std::env::temp_dir().join(format!("nova-dbg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        // Not --dev: that binds fixed ports. Development commands alone open
        // the debug listener on a free port; standard input stays piped (the
        // server stops when its parent goes).
        let mut child = Command::new(bin)
            .args(["--dev-commands", "--data-dir", data.to_str().unwrap()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start nova-server");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        assert!(line.contains("\"debug\""), "the announcement names no debug channel: {line}");
        // server.json is written at start; wait for it rather than assume.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !data.join("server.json").exists() {
            assert!(Instant::now() < deadline, "no server.json in {}", data.display());
            std::thread::sleep(Duration::from_millis(20));
        }
        Server { child, data }
    }

    /// Run `nova-dbg --data-dir <data> args...`: (exit ok, stdout, stderr).
    fn dbg(&self, args: &[&str]) -> (bool, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_nova-dbg"))
            .arg("--data-dir")
            .arg(&self.data)
            .args(args)
            .env_remove("NOVA_DATA_DIR")
            .output()
            .expect("run nova-dbg");
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    /// The one JSON document a successful command prints.
    fn json(&self, args: &[&str]) -> Value {
        let (ok, out, err) = self.dbg(args);
        assert!(ok, "nova-dbg {args:?} failed: {err}");
        serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("nova-dbg {args:?} printed no JSON ({e}): {out}"))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

#[test]
fn status_inspect_control_and_topic_through_the_binary() {
    let Some(bin) = server_bin() else {
        eprintln!("skipped: no target/debug/nova-server");
        return;
    };
    let server = Server::start(&bin, "e2e");

    // status: the announcement as JSON, no KSP, nothing yet.
    let status = server.json(&["status"]);
    assert!(status["announcement"]["nova_server"]["debug"].is_string(), "{status}");
    assert_eq!(status["ksp_attached"], Value::Bool(false), "{status}");
    assert_eq!(status["vessels"], 0, "{status}");

    // inspect world: text, and inspecting changes nothing.
    let world = server.json(&["inspect", "world"]);
    let text = world["text"].as_str().unwrap();
    assert!(!text.is_empty());
    assert_eq!(server.json(&["inspect", "world"])["text"].as_str().unwrap(), text, "inspection must not change the world");
    let (ok, raw, _) = server.dbg(&["inspect", "world", "--raw"]);
    assert!(ok && raw.trim_end() == text.trim_end());

    // control: DevPlace a probe into a circular orbit of Kerbin (body 1),
    // from JSON in the .proto's names, read from standard input.
    let place = r#"{"dev_place": {"craft": "probe", "name": "Debugged",
        "orbit": {"body": 1, "semi_major_axis": 800000, "eccentricity": 0, "inclination": 0,
                  "lan": 0, "argument_of_periapsis": 0, "mean_anomaly_at_epoch": 0, "epoch": 0},
        "activate": true}}"#;
    let out = Command::new(env!("CARGO_BIN_EXE_nova-dbg"))
        .arg("--data-dir")
        .arg(&server.data)
        .args(["control", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            use std::io::Write;
            c.stdin.take().unwrap().write_all(place.as_bytes())?;
            c.wait_with_output()
        })
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "control dev_place failed: {}{stdout}", String::from_utf8_lossy(&out.stderr));
    let result: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(result["status"], "STATUS_OK", "{result}");
    let vessel = result["vessel"].as_u64().unwrap();
    assert!(vessel > 0, "{result}");

    // A refused command prints its result and exits nonzero.
    let (ok, out, err) = server.dbg(&["control", r#"{"dev_place": {"craft": "no-such-craft"}}"#]);
    assert!(!ok && out.contains("STATUS_UNKNOWN_TARGET") && err.contains("no craft"), "{out} {err}");
    // So does JSON that is not a command, before reaching the server.
    let (ok, _, err) = server.dbg(&["control", r#"{"dev_plaice": {}}"#]);
    assert!(!ok && !err.is_empty());

    // The server now holds it: status, inspection and the vessels topic agree.
    assert_eq!(server.json(&["status"])["vessels"], 1);
    assert!(server.json(&["inspect", "vessel", &vessel.to_string()])["text"].as_str().unwrap().contains("Debugged"));
    let vessels = server.json(&["topic", "vessels"]);
    let list = vessels["vessels"]["vessels"].as_array().unwrap_or_else(|| panic!("{vessels}"));
    let entry = list.iter().find(|v| v["id"].as_u64() == Some(vessel)).unwrap_or_else(|| panic!("{vessels}"));
    assert_eq!(entry["name"], "Debugged");
    let clock = server.json(&["topic", "TOPIC_KIND_CLOCK"]);
    assert!(clock["clock"]["ut"].is_number(), "{clock}");

    // A vessel's topic by id.
    let orbit = server.json(&["topic", "vessel_orbit", &vessel.to_string()]);
    assert!(orbit.get("orbit").is_some(), "{orbit}");
}

#[test]
fn no_server_is_an_error_on_stderr() {
    let dir = std::env::temp_dir().join(format!("nova-dbg-none-{}", std::process::id()));
    let out = Command::new(env!("CARGO_BIN_EXE_nova-dbg")).arg("--data-dir").arg(&dir).arg("status").env_remove("NOVA_DATA_DIR").output().unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no server announced"));
}
