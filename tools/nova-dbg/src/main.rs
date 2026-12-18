//! `nova-dbg`: a running nova-server from the shell, as JSON.
//!
//! Output is JSON on stdout (one document, or one per line for a stream);
//! errors go to stderr with a nonzero exit. Commands and topic payloads are
//! protobuf's JSON mapping with the `.proto` names
//! (`{"dev_place": {"craft": "probe", "orbit": {...}}}`), so whatever a
//! `.proto` file gains is usable here unchanged.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand};
use nova_dbg::{arg_or_stdin, parse_control, parse_topic_kind, parse_topic_op, strip_sub, to_json, DebugClient, Request, Response, Target};
use nova_proto::debug as dbg;
use nova_proto::topics as tp;
use nova_dbg::topics::TopicClient;
use serde_json::{json, Value};

#[derive(Parser)]
#[command(name = "nova-dbg", about = "Nova's debug channel: look into and act on a running nova-server (development only)")]
struct Cli {
    /// The server's data directory: its announcement is <DIR>/server.json.
    #[arg(long, global = true, env = "NOVA_DATA_DIR")]
    data_dir: Option<PathBuf>,
    /// The debug channel's HOST:PORT, over the announcement's.
    #[arg(long, global = true)]
    addr: Option<String>,
    /// The server's token, over the announcement's.
    #[arg(long, global = true)]
    token: Option<String>,
    /// The topic channel's URL (ws://HOST:PORT/topics), over the announcement's.
    #[arg(long, global = true)]
    topics: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// The announcement, the clock, the scene, KSP attached or not, the connections.
    Status,
    /// A part of the server's state as text: world | vessel N | group N | trajectory N | ground N | proximity | craft | clients | config | shapes.
    Inspect {
        root: String,
        id: Option<u32>,
        /// Print the text itself instead of a JSON string.
        #[arg(long)]
        raw: bool,
    },
    /// Any control-channel command (nova.control.Command), as if KSP sent it: '{"stage": {}}'. `-` reads stdin.
    Control {
        json: String,
        /// Seconds to wait for the result.
        #[arg(long, default_value_t = 30.0)]
        timeout: f64,
    },
    /// Any topic-channel command op (the UI's operations): '{"set_test_load": {...}}'. `-` reads stdin.
    Op { json: String },
    /// A topic as JSON (kind by name: clock, vessels, vessel_tanks, ...); --watch streams until Ctrl-C.
    Topic {
        kind: String,
        #[arg(default_value_t = 0)]
        id: u32,
        #[arg(long)]
        watch: bool,
        /// Seconds between polls while watching (each poll is a ping, which keeps the connection alive).
        #[arg(long, default_value_t = 0.25)]
        interval: f64,
    },
    /// Evaluate C# in the attached KSP and print the value as JSON. `-` reads stdin.
    Ksp {
        code: Option<String>,
        /// Read the code from a file.
        #[arg(short = 'f', long = "file", conflicts_with = "code")]
        file: Option<PathBuf>,
        /// Depth of objects expanded (0: the client's default).
        #[arg(long, default_value_t = 0)]
        depth: u32,
        /// Cap on the JSON's size (0: the client's default).
        #[arg(long, default_value_t = 0)]
        max_bytes: u32,
        /// Seconds to wait.
        #[arg(long, default_value_t = 10.0)]
        timeout: f64,
    },
    /// A PNG of the attached KSP's screen.
    Screenshot {
        #[arg(short = 'o', long = "out", default_value = "screenshot.png")]
        out: PathBuf,
        /// Scale down to at most this width (0: as rendered).
        #[arg(long, default_value_t = 0)]
        max_width: u32,
        #[arg(long, default_value_t = 10.0)]
        timeout: f64,
    },
    /// Advance the world by SECONDS of UT at once (no KSP attached).
    Advance { seconds: f64 },
    /// Run the world's clock at RATE x real time (no KSP attached), until `stop`.
    Run { rate: f64 },
    /// Stop the clock `run` started.
    Stop,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("nova-dbg: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn print(v: &Value) -> Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{v}")?;
    out.flush()?;
    Ok(())
}

fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s.clamp(0.001, 86_400.0))
}

fn ms(s: f64) -> u32 {
    (s.clamp(0.0, 86_400.0) * 1000.0) as u32
}

/// The debug requests that wait on nothing get this long.
const QUICK: Duration = Duration::from_secs(10);

fn run(cli: Cli) -> Result<ExitCode> {
    let target = Target::discover(cli.data_dir.as_deref(), cli.addr.as_deref(), cli.token.as_deref(), cli.topics.as_deref())?;
    let debug = || DebugClient::connect(target.debug_addr()?, &target.token);

    match cli.cmd {
        Cmd::Status => {
            let Response::Status(s) = debug()?.request(Request::Status(dbg::Status {}), QUICK)? else { bail!("unexpected answer to Status") };
            let mut v = to_json(&s);
            // The announcement is JSON in a string: print it as JSON.
            if let Ok(a) = serde_json::from_str::<Value>(&s.announcement) {
                v["announcement"] = a;
            }
            print(&v)?;
        }
        Cmd::Inspect { root, id, raw } => {
            let req = Request::Inspect(dbg::Inspect { root: root.clone(), id: id.unwrap_or(0) });
            let Response::Text(text) = debug()?.request(req, QUICK)? else { bail!("unexpected answer to Inspect") };
            if raw {
                println!("{text}");
            } else {
                print(&json!({ "root": root, "id": id, "text": text }))?;
            }
        }
        Cmd::Control { json, timeout } => {
            let mut c = parse_control(&arg_or_stdin(&json)?)?;
            c.id = 1;
            let Response::Control(r) = debug()?.request(Request::Control(c), secs(timeout))? else { bail!("unexpected answer to a control command") };
            print(&to_json(&r))?;
            if r.status != nova_proto::control::Status::Ok as i32 {
                eprintln!("nova-dbg: {}: {}", r.status().as_str_name(), r.message);
                return Ok(ExitCode::FAILURE);
            }
        }
        Cmd::Op { json } => {
            let op = parse_topic_op(&arg_or_stdin(&json)?)?;
            let mut probe = TopicClient::connect(target.topics_url()?, &target.token)?;
            let r = probe.command(op)?;
            print(&to_json(&r))?;
            if r.status != tp::CommandStatus::Ok as i32 {
                eprintln!("nova-dbg: {}: {}", r.status().as_str_name(), r.message);
                return Ok(ExitCode::FAILURE);
            }
        }
        Cmd::Topic { kind, id, watch, interval } => return topic(&target, &kind, id, watch, interval),
        Cmd::Ksp { code, file, depth, max_bytes, timeout } => {
            let code = match (code, file) {
                (_, Some(f)) => std::fs::read_to_string(&f).with_context(|| format!("reading {}", f.display()))?,
                (Some(c), None) => arg_or_stdin(&c)?,
                (None, None) => bail!("give the C# to evaluate, `-` for stdin, or -f FILE"),
            };
            let req = Request::Eval(dbg::Eval { code, depth, max_bytes, timeout_ms: ms(timeout) });
            // The server times the evaluation out; wait a little longer for its answer.
            let Response::Json(j) = debug()?.request(req, secs(timeout + 5.0))? else { bail!("unexpected answer to Eval") };
            println!("{}", j.trim_end());
        }
        Cmd::Screenshot { out, max_width, timeout } => {
            let req = Request::Screenshot(dbg::Screenshot { max_width, timeout_ms: ms(timeout) });
            let Response::Png(png) = debug()?.request(req, secs(timeout + 5.0))? else { bail!("unexpected answer to Screenshot") };
            std::fs::write(&out, &png).with_context(|| format!("writing {}", out.display()))?;
            print(&json!({ "path": nova_dbg::absolute(&out).display().to_string(), "bytes": png.len() }))?;
        }
        Cmd::Advance { seconds } => clock(debug()?, Request::Advance(dbg::Advance { seconds }))?,
        Cmd::Run { rate } => clock(debug()?, Request::Run(dbg::Run { rate }))?,
        Cmd::Stop => clock(debug()?, Request::Stop(dbg::Stop {}))?,
    }
    Ok(ExitCode::SUCCESS)
}

fn clock(mut c: DebugClient, req: Request) -> Result<()> {
    // Advancing a long way runs the simulations through it: allow for that.
    let Response::Clock(r) = c.request(req, Duration::from_secs(120))? else { bail!("unexpected answer to a clock request") };
    print(&to_json(&r))
}

fn topic(target: &Target, kind: &str, id: u32, watch: bool, interval: f64) -> Result<ExitCode> {
    use tp::server_event::Kind as Ev;
    let kind = parse_topic_kind(kind)?;
    let mut probe = TopicClient::connect(target.topics_url()?, &target.token)?;
    let sub = probe.subscribe(kind, id)?;

    // This subscription's events among what has arrived, oldest first.
    let mine = |probe: &mut TopicClient| -> Vec<tp::ServerEvent> {
        let events = probe
            .events
            .drain(..)
            .filter(|e| match &e.kind {
                Some(Ev::Data(d)) => d.sub == sub,
                Some(Ev::Absent(a)) => a.sub == sub,
                _ => false,
            })
            .collect();
        events
    };

    if !watch {
        let events = mine(&mut probe);
        // The latest full frame (the answer to the subscription, unless a
        // newer one came in the same round trip).
        let full = events.iter().rev().find(|e| matches!(&e.kind, Some(Ev::Data(d)) if !d.delta));
        return match full.or(events.last()).and_then(|e| e.kind.as_ref()) {
            Some(Ev::Data(d)) => {
                let mut v = to_json(d);
                if let Some(o) = v.as_object_mut() {
                    o.remove("sub");
                    o.remove("delta");
                }
                print(&v)?;
                Ok(ExitCode::SUCCESS)
            }
            Some(Ev::Absent(a)) => {
                print(&strip_sub(json!({ "absent": to_json(a) })))?;
                eprintln!("nova-dbg: topic {} {id} is absent: {}", kind.as_str_name(), a.reason().as_str_name());
                Ok(ExitCode::FAILURE)
            }
            _ => Err(anyhow!("no answer to the subscription")),
        };
    }

    // A stream: every event for the subscription, one per line. Each poll is
    // a ping, so the server never sees the connection silent for 30 s.
    loop {
        for e in mine(&mut probe) {
            print(&strip_sub(to_json(&e)))?;
        }
        std::thread::sleep(Duration::from_secs_f64(interval.clamp(0.01, 10.0)));
        probe.sync()?;
    }
}
