//! `nova-server replay <journal>`: a journal run again through this binary
//! (docs/superpowers/specs/2026-12-19-black-box-design.md).
//!
//! - It refuses a journal another executable wrote (exit 2), and one it
//!   cannot read or that has no header (exit 3). A journal cut off
//!   mid-record (a server killed while writing) replays to its last whole
//!   record, with a note.
//! - It runs in a data directory of its own, `--out` (default
//!   `tmp/replay-<journal's stem>/`), never the recorded one. What an
//!   earlier replay left there (saves, craft files, saves at a point,
//!   traces, the off-record log) is removed first, and the craft files the
//!   journal carries are written there.
//! - `--save-at <point>` writes the world there as `<out>/at-<tick>.nvs`,
//!   and the replay goes on.
//! - `--until <point>` stops there and serves the debug channel for
//!   `nova-dbg --data-dir <out>` (`<out>/server.json`, a fresh token):
//!   `inspect` reads the core, `advance <s>` feeds the journal on, and a
//!   `control` command, and the topic channel's messages (`op`, `topic`:
//!   served on the topic URL it announces, as a live server's), go through
//!   [`Core::handle`] off the record (logged with their tick to
//!   `<out>/off-record.jsonl` and to stderr, all but a topic peer's pings;
//!   the replay carries on from what they made). A topic peer gets what the
//!   core sends it, also while `advance` feeds the journal. `stop` ends the
//!   process.
//!
//! - `--trace <subsystem,...>` writes what those subsystems compute
//!   (`physics`, `attitude`, `aero`, `resources`, `trajectory`,
//!   `structure`) to `<out>/<subsystem>.jsonl`, one JSON object a line
//!   (`crate::trace`), narrowed to `--vessel N` (repeatable) and to the
//!   inputs from `--from` (the tracer set once it is reached) to `--to` (the
//!   input that reaches it the last traced). Off-record inputs are traced
//!   too.
//!
//! A point is a tick (`123`) or a UT (`ut=4567.8`), reached by the first
//! input after which the core's tick or UT is at or past it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use nova_proto::{control as cp, debug as dp};

use super::{pj, read_journal, recorded_config, Replay};
use crate::core::{Core, Input, Output};
use nova_proto::topics as tp;
use crate::net::{DebugOnly, DebugOnlyHandler};
use crate::topics::ConnId;
use crate::trace::{Subsystem, Tracer};

/// The executable's hash differs from the journal's.
const EXIT_OTHER_BINARY: u8 = 2;
/// The journal cannot be read, or has no header.
const EXIT_UNREADABLE: u8 = 3;
/// Anything else that keeps the replay from running (its output directory).
const EXIT_FAILED: u8 = 1;

/// A point in a journal: a tick, or a UT.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum At {
    Tick(u64),
    Ut(f64),
}

impl At {
    /// Whether `core` is at or past this point.
    pub fn reached(&self, core: &Core) -> bool {
        match *self {
            At::Tick(n) => core.tick() >= n,
            At::Ut(x) => core.ut() >= x,
        }
    }
}

impl std::fmt::Display for At {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            At::Tick(n) => write!(f, "tick {n}"),
            At::Ut(x) => write!(f, "UT {x}"),
        }
    }
}

impl std::str::FromStr for At {
    type Err = String;

    fn from_str(s: &str) -> Result<At, String> {
        match s.strip_prefix("ut=") {
            Some(x) => match x.parse::<f64>() {
                Ok(x) if x.is_finite() => Ok(At::Ut(x)),
                _ => Err(format!("{s:?}: give a UT in seconds, ut=4567.8")),
            },
            None => s.parse().map(At::Tick).map_err(|_| format!("{s:?}: give a tick (123) or a UT (ut=4567.8)")),
        }
    }
}

/// `nova-server replay`'s command line.
#[derive(clap::Args, Debug)]
pub struct ReplayArgs {
    /// The journal (`<data dir>/journal/*.nvj`).
    pub journal: PathBuf,
    /// Where the replay writes (its data directory, saves and logs).
    /// Default: tmp/replay-<journal's stem>/ under the current directory.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Stop here (a tick, or ut=<seconds>) and serve the debug channel for
    /// nova-dbg --data-dir <out>.
    #[arg(long)]
    pub until: Option<At>,
    /// Write the world here (a tick, or ut=<seconds>) to <out>/at-<tick>.nvs,
    /// and go on.
    #[arg(long)]
    pub save_at: Option<At>,
    /// Worker threads for the resource simulations (0: one per physical
    /// core). Results are the same for any number.
    #[arg(long, default_value_t = 0)]
    pub sim_threads: usize,
    /// Trace these subsystems (comma-separated: physics, attitude, aero,
    /// resources, trajectory, structure) to <out>/<subsystem>.jsonl.
    #[arg(long, value_delimiter = ',')]
    pub trace: Vec<Subsystem>,
    /// Trace only records about this vessel (repeatable), and those about
    /// none.
    #[arg(long, requires = "trace")]
    pub vessel: Vec<u32>,
    /// Start tracing here (a tick, or ut=<seconds>); default: the start.
    #[arg(long, requires = "trace")]
    pub from: Option<At>,
    /// Stop tracing here (a tick, or ut=<seconds>); default: the end.
    #[arg(long, requires = "trace")]
    pub to: Option<At>,
}

/// Where tracing is in a replay.
#[derive(Copy, Clone, Debug, PartialEq)]
enum TraceState {
    /// Waiting for `--from`.
    Before,
    On,
    /// Past `--to`.
    Done,
}

/// The replay's trace: what it asks for, and a file per subsystem.
struct Traced {
    subsystems: BTreeSet<Subsystem>,
    vessels: Option<BTreeSet<u32>>,
    from: Option<At>,
    to: Option<At>,
    state: TraceState,
    files: BTreeMap<Subsystem, (PathBuf, std::io::BufWriter<std::fs::File>, u64)>,
}

/// Run `nova-server replay`.
pub fn run(args: ReplayArgs) -> ExitCode {
    let start = Instant::now();
    let bytes = match std::fs::read(&args.journal) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("nova-server replay: cannot read {}: {e}", args.journal.display());
            return ExitCode::from(EXIT_UNREADABLE);
        }
    };
    let (records, note) = read_journal(&bytes);
    if let Some(note) = &note {
        eprintln!("nova-server replay: {}: {note}", args.journal.display());
    }
    let Some(pj::record::Kind::Header(header)) = records.first().and_then(|r| r.kind.clone()) else {
        eprintln!("nova-server replay: {} has no header: it is no journal", args.journal.display());
        return ExitCode::from(EXIT_UNREADABLE);
    };

    // Only the binary that recorded gives the same run.
    let (own, own_path) = super::file::executable();
    if own.is_empty() || header.executable_sha256 != own {
        eprintln!(
            "nova-server replay: this journal was written by {} (sha256 {}), not this binary {} (sha256 {}): replay it with that file",
            header.executable_path,
            hex(&header.executable_sha256),
            own_path,
            hex(&own)
        );
        return ExitCode::from(EXIT_OTHER_BINARY);
    }

    let out = args.out.clone().unwrap_or_else(|| {
        let stem = args.journal.file_stem().map_or_else(|| "journal".into(), |s| s.to_string_lossy().into_owned());
        PathBuf::from("tmp").join(format!("replay-{stem}"))
    });
    let out = std::path::absolute(&out).unwrap_or(out);
    let Some(config) = header.config.as_ref() else {
        eprintln!("nova-server replay: {}: the header has no server configuration", args.journal.display());
        return ExitCode::from(EXIT_UNREADABLE);
    };
    if same_dir(&out, Path::new(&config.data_dir)) {
        eprintln!("nova-server replay: {} is the recorded data directory; a replay never writes there: give another --out", out.display());
        return ExitCode::from(EXIT_FAILED);
    }
    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("nova-server replay: cannot make {}: {e}", out.display());
        return ExitCode::from(EXIT_FAILED);
    }
    let log_path = out.join("nova-server.log");
    if let Err(e) = crate::logging::init(&log_path, log::LevelFilter::Info, false, start) {
        eprintln!("nova-server replay: cannot open the log {}: {e}", log_path.display());
        return ExitCode::from(EXIT_FAILED);
    }
    // An earlier replay's leftovers into this directory are not this one's.
    let _ = std::fs::remove_file(out.join(OFF_RECORD));
    for s in Subsystem::ALL {
        let _ = std::fs::remove_file(out.join(format!("{}.jsonl", s.name())));
    }
    // Its saves at a point; its saves and craft files are emptied by
    // `Replay::open`.
    if let Ok(dir) = std::fs::read_dir(&out) {
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("at-") && name.ends_with(".nvs") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let traced = if args.trace.is_empty() {
        None
    } else {
        let mut files = BTreeMap::new();
        for &s in &args.trace {
            let path = out.join(format!("{}.jsonl", s.name()));
            match std::fs::File::create(&path) {
                Ok(f) => {
                    files.insert(s, (path, std::io::BufWriter::new(f), 0));
                }
                Err(e) => {
                    eprintln!("nova-server replay: cannot make {}: {e}", path.display());
                    return ExitCode::from(EXIT_FAILED);
                }
            }
        }
        Some(Traced {
            subsystems: args.trace.iter().copied().collect(),
            vessels: (!args.vessel.is_empty()).then(|| args.vessel.iter().copied().collect()),
            from: args.from,
            to: args.to,
            state: TraceState::Before,
            files,
        })
    };

    let cfg = recorded_config(config, out.clone());
    let mut replay = match Replay::open(records, cfg) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("nova-server replay: {}: {e}", args.journal.display());
            return ExitCode::from(EXIT_UNREADABLE);
        }
    };
    replay.core_mut().set_sim_workers(args.sim_threads);
    log::info!(target: "journal", "replaying {} ({} inputs) into {}", args.journal.display(), replay.remaining(), out.display());

    let mut run = Run { replay, out, save_at: args.save_at, fed: 0, token: config.token.clone(), traced };
    let ended = loop {
        if let Some(until) = args.until {
            if run.fed > 0 && until.reached(run.replay.core()) {
                break false;
            }
        }
        if run.step().is_none() {
            break true;
        }
    };
    if ended {
        eprintln!("nova-server replay: {}", run.where_now("replayed to the end"));
        if let Some(note) = &note {
            eprintln!("nova-server replay: the journal is cut off: replayed to its last complete record ({note})");
        }
        if let Some(at) = run.save_at {
            eprintln!("nova-server replay: the journal ends before {at}: no save written");
        }
    }
    run.flush_trace();
    if let Some(t) = &run.traced {
        if t.state == TraceState::Before {
            if let Some(from) = t.from {
                eprintln!("nova-server replay: the replay did not reach {from}: nothing traced");
            }
        }
        for (path, _, n) in t.files.values() {
            eprintln!("nova-server replay: {n} trace records in {}", path.display());
        }
    }
    match args.until {
        Some(until) => {
            if ended {
                eprintln!("nova-server replay: the journal ends before {until}: stopping at its end");
            }
            let journal = std::path::absolute(&args.journal).unwrap_or(args.journal.clone());
            run.serve(&journal, start)
        }
        None => ExitCode::SUCCESS,
    }
}

/// The off-record log, in `--out`.
const OFF_RECORD: &str = "off-record.jsonl";

struct Run {
    replay: Replay,
    out: PathBuf,
    /// The save still to write.
    save_at: Option<At>,
    /// Journal inputs fed.
    fed: u64,
    /// The recorded server's token, which the core's debug channel asks for.
    token: String,
    /// `--trace`.
    traced: Option<Traced>,
}

impl Run {
    /// Feed the journal's next input, and what the core answered; `None` at
    /// the journal's end.
    fn step(&mut self) -> Option<Output> {
        if let Some(t) = self.traced.as_mut().filter(|t| t.state == TraceState::Before) {
            if t.from.is_none_or(|from| from.reached(self.replay.core())) {
                t.state = TraceState::On;
                self.replay.core_mut().set_tracer(Some(Tracer::new(t.subsystems.clone(), t.vessels.clone())));
            }
        }
        let mut out = self.replay.step()?;
        self.fed += 1;
        self.write_trace(&mut out);
        if let Some(t) = self.traced.as_mut().filter(|t| t.state == TraceState::On) {
            if t.to.is_some_and(|to| to.reached(self.replay.core())) {
                t.state = TraceState::Done;
                self.replay.core_mut().set_tracer(None);
            }
        }
        if let Some(at) = self.save_at.filter(|at| at.reached(self.replay.core())) {
            self.save_at = None;
            let core = self.replay.core();
            let path = self.out.join(format!("at-{}.nvs", core.tick()));
            match crate::save::write_atomic(&path, &crate::save::encode(core.world())) {
                Ok(()) => eprintln!("nova-server replay: {}", self.where_now(&format!("wrote {} at {at}", path.display()))),
                Err(e) => eprintln!("nova-server replay: cannot write {}: {e}", path.display()),
            }
        }
        Some(out)
    }

    /// Write `out`'s trace records to their subsystems' files.
    fn write_trace(&mut self, out: &mut Output) {
        let records = std::mem::take(&mut out.trace);
        let Some(t) = self.traced.as_mut() else { return };
        for r in &records {
            let Some((path, file, n)) = t.files.get_mut(&r.subsystem) else { continue };
            if let Err(e) = writeln!(file, "{}", crate::trace::to_json_line(r)) {
                eprintln!("nova-server replay: cannot write {}: {e}", path.display());
            }
            *n += 1;
        }
    }

    fn flush_trace(&mut self) {
        if let Some(t) = self.traced.as_mut() {
            for (path, file, _) in t.files.values_mut() {
                if let Err(e) = file.flush() {
                    eprintln!("nova-server replay: cannot write {}: {e}", path.display());
                }
            }
        }
    }

    fn where_now(&self, what: &str) -> String {
        let core = self.replay.core();
        format!("{what}: {} inputs, tick {}, UT {:.3}", self.fed, core.tick(), core.ut())
    }

    /// Stopped: the debug channel for nova-dbg until a peer says `stop`.
    fn serve(mut self, journal: &Path, start: Instant) -> ExitCode {
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(e) => {
                eprintln!("nova-server replay: cannot start the runtime: {e}");
                return ExitCode::from(EXIT_FAILED);
            }
        };
        runtime.block_on(async move {
            let listener = match tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("nova-server replay: cannot open the debug channel: {e}");
                    return ExitCode::from(EXIT_FAILED);
                }
            };
            let topics = match tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("nova-server replay: cannot open the topic channel: {e}");
                    return ExitCode::from(EXIT_FAILED);
                }
            };
            let (Ok(addr), Ok(topics_addr)) = (listener.local_addr(), topics.local_addr()) else { return ExitCode::from(EXIT_FAILED) };
            let topics_url = format!("ws://{topics_addr}{}", crate::net::TOPICS_PATH);
            let token = crate::net::random_hex();
            let instance = crate::net::random_hex();
            // As a live server's announcement, with the channels a stopped
            // replay serves (no KSP's: control and real-time).
            let announcement = serde_json::json!({
                "nova_server": {
                    "debug": addr.to_string(),
                    "topics": topics_url,
                    "token": token,
                    "pid": std::process::id(),
                    "log": self.out.join("nova-server.log").display().to_string(),
                    "build": crate::BUILD,
                    "instance": instance,
                    "dev": false,
                    "protocol": { "topics": tp::PROTOCOL, "debug": dp::PROTOCOL },
                    "replay": journal.display().to_string(),
                }
            })
            .to_string();
            let server_json = self.out.join("server.json");
            if let Err(e) = crate::save::write_atomic(&server_json, announcement.as_bytes()) {
                eprintln!("nova-server replay: cannot write {}: {e}", server_json.display());
                return ExitCode::from(EXIT_FAILED);
            }
            eprintln!(
                "nova-server replay: {}; the debug channel is on {addr}, topics on {topics_url}: nova-dbg --data-dir {}",
                self.where_now("stopped"),
                self.out.display()
            );
            let welcome = dp::Welcome { protocol: dp::PROTOCOL, build: crate::BUILD.to_string(), instance };
            let opts = crate::net::Options {
                dev: false,
                allowed_origins: Vec::new(),
                linger: std::time::Duration::ZERO,
                watch_stdin: false,
                data_dir: self.out.clone(),
                fast_clock: false,
                lockstep: false,
            };
            let mut stopped = Stopped {
                run: &mut self,
                announcement: announcement.clone(),
                journal: journal.display().to_string(),
                token: token.clone(),
                off_record: false,
                next_conn: ConnId::MAX,
                debug_conns: Vec::new(),
                topic_conns: Vec::new(),
                topics_out: Vec::new(),
                topics_closed: Vec::new(),
                next_request: 1,
            };
            let reason = crate::net::serve_debug_only(listener, Some(topics), opts, &token, welcome, &mut stopped).await;
            log::info!(target: "journal", "the replay stops: {reason} ({:.1} s)", start.elapsed().as_secs_f64());
            if std::fs::read_to_string(&server_json).is_ok_and(|text| text == announcement) {
                let _ = std::fs::remove_file(&server_json);
            }
            ExitCode::SUCCESS
        })
    }
}

/// A replay stopped at a point, answering the debug and topic channels.
///
/// Connections into the core are the replay's own, with ids from
/// `u64::MAX` down (a recorded run's are small): one debug connection per
/// debug peer that sends a command, and one per topic connection. Each is
/// paired with the network loop's id for its peer.
struct Stopped<'a> {
    run: &'a mut Run,
    announcement: String,
    journal: String,
    /// The token the replay announces (the core asks for the recorded one).
    token: String,
    /// Something has been sent to it: it is no longer the recorded run.
    off_record: bool,
    /// The next id for a connection into the core.
    next_conn: ConnId,
    /// (peer, core) for the debug connections commands come on.
    debug_conns: Vec<(ConnId, ConnId)>,
    /// (peer, core) for topic connections.
    topic_conns: Vec<(ConnId, ConnId)>,
    /// What the core has sent topic peers, under the peers' ids, not yet
    /// taken by the network loop; and the peers it closed.
    topics_out: Vec<(ConnId, tp::ServerMessage)>,
    topics_closed: Vec<ConnId>,
    /// Request ids on the debug connections.
    next_request: u32,
}

impl DebugOnlyHandler for Stopped<'_> {
    fn debug(&mut self, peer: ConnId, request: dp::debug_request::Kind) -> DebugOnly {
        self.request(peer, request)
    }

    fn topic(&mut self, input: Input) {
        let now = self.run.replay.now();
        let input = match input {
            Input::TopicOpened(peer) => {
                let c = self.take_conn();
                self.topic_conns.push((peer, c));
                Input::TopicOpened(c)
            }
            Input::Topic(peer, mut msg) => {
                let Some(c) = self.topic_conn(peer) else { return };
                match &mut msg.kind {
                    // Keeping a connection alive changes nothing.
                    Some(tp::client_message::Kind::Ping(_)) => {}
                    kind => {
                        // The core asks for the recorded server's token; a
                        // peer gives the replay's.
                        if let Some(tp::client_message::Kind::Hello(hello)) = kind {
                            hello.token = if hello.token == self.token { self.run.token.clone() } else { format!("{}-not-this-replay's", self.run.token) };
                        }
                        let request = match kind {
                            Some(tp::client_message::Kind::Hello(h)) => format!("Hello {{ protocol: {}, client: {:?} }}", h.protocol, h.client),
                            other => format!("{other:?}"),
                        };
                        self.log_off_record("topic", request);
                    }
                }
                Input::Topic(c, msg)
            }
            Input::TopicClosed(peer) => {
                let Some(i) = self.topic_conns.iter().position(|(p, _)| *p == peer) else { return };
                let (_, c) = self.topic_conns.remove(i);
                Input::TopicClosed(c)
            }
            _ => return,
        };
        let mut out = self.run.replay.core_mut().handle(now, input);
        self.run.write_trace(&mut out);
        self.run.flush_trace();
        self.take_topics(out);
    }

    fn topic_out(&mut self) -> (Vec<(ConnId, tp::ServerMessage)>, Vec<ConnId>) {
        (std::mem::take(&mut self.topics_out), std::mem::take(&mut self.topics_closed))
    }
}

impl Stopped<'_> {
    fn take_conn(&mut self) -> ConnId {
        let c = self.next_conn;
        self.next_conn -= 1;
        c
    }

    fn topic_conn(&self, peer: ConnId) -> Option<ConnId> {
        self.topic_conns.iter().find(|(p, _)| *p == peer).map(|&(_, c)| c)
    }

    /// From what the core answered, what goes to the replay's topic peers;
    /// everything else is dropped.
    fn take_topics(&mut self, out: Output) {
        for (c, msg) in out.topics {
            if let Some(&(peer, _)) = self.topic_conns.iter().find(|(_, k)| *k == c) {
                self.topics_out.push((peer, msg));
            }
        }
        for c in out.close_topics {
            if let Some(i) = self.topic_conns.iter().position(|(_, k)| *k == c) {
                let (peer, _) = self.topic_conns.remove(i);
                self.topics_closed.push(peer);
            }
        }
    }

    /// A request from outside the journal, logged with its tick to
    /// `<out>/off-record.jsonl` and to stderr.
    fn log_off_record(&mut self, kind: &str, request: String) {
        self.off_record = true;
        let core = self.run.replay.core();
        let line = serde_json::json!({
            "tick": core.tick(),
            "ut": core.ut(),
            "kind": kind,
            "request": request,
        });
        eprintln!("nova-server replay: off the record: {line}");
        let path = self.run.out.join(OFF_RECORD);
        let written = std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| writeln!(f, "{line}"));
        if let Err(e) = written {
            eprintln!("nova-server replay: cannot write {}: {e}", path.display());
        }
    }

    fn request(&mut self, peer: ConnId, kind: dp::debug_request::Kind) -> DebugOnly {
        use dp::debug_request::Kind as Req;
        use dp::debug_response::Kind as Resp;
        let answer = match kind {
            Req::Hello(_) => Resp::Error("this connection has already said Hello".into()),
            Req::Status(_) => Resp::Status(self.status()),
            Req::Inspect(i) => match self.run.replay.core().debug_inspect(&i.root, i.id) {
                Ok(text) => Resp::Text(text),
                Err(why) => Resp::Error(why),
            },
            Req::Advance(a) => {
                if !(a.seconds.is_finite() && a.seconds >= 0.0) {
                    Resp::Error(format!("cannot advance by {} s", a.seconds))
                } else {
                    let to = self.run.replay.core().ut() + a.seconds;
                    while self.run.replay.core().ut() < to {
                        match self.run.step() {
                            // A topic peer watches the replay go on.
                            Some(out) => self.take_topics(out),
                            None => {
                                eprintln!("nova-server replay: {}", self.run.where_now("the journal has ended"));
                                break;
                            }
                        }
                    }
                    self.run.flush_trace();
                    Resp::Clock(self.clock())
                }
            }
            Req::Control(cmd) => self.control(peer, cmd),
            Req::Eval(_) | Req::Screenshot(_) => Resp::Error("no KSP in a replay".into()),
            Req::Run(_) => Resp::Error("a replay only advances".into()),
            Req::AeroModelOf(_) => Resp::Error("a replay does not serve aerodynamic models".into()),
            Req::Stop(_) => return DebugOnly::Stop(Resp::Clock(self.clock())),
        };
        DebugOnly::Answer(answer)
    }

    fn status(&self) -> dp::StatusReply {
        dp::StatusReply {
            announcement: self.announcement.clone(),
            ksp_attached: false,
            journal: self.journal.clone(),
            off_record: self.off_record,
            ..self.run.replay.core().debug_status()
        }
    }

    fn clock(&self) -> dp::ClockReply {
        dp::ClockReply { running: false, ..self.run.replay.core().debug_status().clock.unwrap_or_default() }
    }

    /// A control command, through [`Core::handle`] on a debug connection of
    /// the core's own, as the debug channel gives one to a live server. Of
    /// its outputs only its answer and what goes to topic peers are kept.
    fn control(&mut self, peer: ConnId, cmd: cp::Command) -> dp::debug_response::Kind {
        let now = self.run.replay.now();
        let conn = match self.debug_conns.iter().find(|(p, _)| *p == peer) {
            Some(&(_, c)) => c,
            None => {
                // Opened and welcomed as a live server's debug peer is, with
                // the recorded token.
                let c = self.take_conn();
                self.debug_conns.push((peer, c));
                let hello = dp::Hello { protocol: dp::PROTOCOL, token: self.run.token.clone(), client: "nova-server replay".into() };
                let core = self.run.replay.core_mut();
                let mut opened = core.handle(now, Input::DebugOpened(c));
                let mut welcomed = core.handle(now, Input::Debug(c, dp::DebugRequest { id: 0, kind: Some(dp::debug_request::Kind::Hello(hello)) }));
                self.run.write_trace(&mut opened);
                self.run.write_trace(&mut welcomed);
                self.take_topics(opened);
                self.take_topics(welcomed);
                c
            }
        };
        let id = self.next_request;
        self.next_request += 1;
        self.log_off_record("control", format!("{:?}", cmd.op));
        let mut out = self.run.replay.core_mut().handle(now, Input::Debug(conn, dp::DebugRequest { id, kind: Some(dp::debug_request::Kind::Control(cmd)) }));
        self.run.write_trace(&mut out);
        self.run.flush_trace();
        let answer = std::mem::take(&mut out.debug)
            .into_iter()
            .find(|(c, r)| *c == conn && r.id == id)
            .and_then(|(_, r)| r.kind)
            .unwrap_or_else(|| dp::debug_response::Kind::Error("the command was taken; its answer comes after ticks a stopped replay does not run".into()));
        self.take_topics(out);
        answer
    }
}

/// Whether two paths name one directory (either may not exist yet).
fn same_dir(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()));
    !b.as_os_str().is_empty() && canon(a) == canon(b)
}

fn hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "none".to_string();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::At;

    #[test]
    fn points_parse() {
        assert_eq!("123".parse::<At>(), Ok(At::Tick(123)));
        assert_eq!("ut=4567.8".parse::<At>(), Ok(At::Ut(4567.8)));
        assert!("ut=".parse::<At>().is_err());
        assert!("ut=inf".parse::<At>().is_err());
        assert!("-1".parse::<At>().is_err());
        assert!("x".parse::<At>().is_err());
    }
}
