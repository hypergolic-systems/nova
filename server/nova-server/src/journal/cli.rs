//! `nova-server replay <journal>`: a journal run again through this binary
//! (docs/superpowers/specs/2026-12-19-black-box-design.md).
//!
//! - It refuses a journal another executable wrote (exit 2), and one it
//!   cannot read or that has no header (exit 3). A journal cut off
//!   mid-record (a server killed while writing) replays to its last whole
//!   record, with a note.
//! - It runs in a data directory of its own, `--out` (default
//!   `tmp/replay-<journal's stem>/`), never the recorded one.
//! - `--save-at <point>` writes the world there as `<out>/at-<tick>.nvs`,
//!   and the replay goes on.
//! - `--until <point>` stops there and serves the debug channel for
//!   `nova-dbg --data-dir <out>` (`<out>/server.json`, a fresh token):
//!   `inspect` reads the core, `advance <s>` feeds the journal on, and a
//!   `control` command goes through [`Core::handle`] off the record (logged
//!   with its tick to `<out>/off-record.jsonl` and to stderr; the replay
//!   carries on from what it made). `stop` ends the process.
//!
//! A point is a tick (`123`) or a UT (`ut=4567.8`), reached by the first
//! input after which the core's tick or UT is at or past it.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use nova_proto::{control as cp, debug as dp};

use super::{pj, read_journal, recorded_config, Replay};
use crate::core::{Core, Input};
use crate::net::DebugOnly;
use crate::topics::ConnId;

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

    let mut run = Run { replay, out, save_at: args.save_at, fed: 0, token: config.token.clone() };
    let ended = loop {
        if let Some(until) = args.until {
            if run.fed > 0 && until.reached(run.replay.core()) {
                break false;
            }
        }
        if !run.step() {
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
}

impl Run {
    /// Feed the journal's next input; false at its end.
    fn step(&mut self) -> bool {
        if self.replay.step().is_none() {
            return false;
        }
        self.fed += 1;
        if let Some(at) = self.save_at.filter(|at| at.reached(self.replay.core())) {
            self.save_at = None;
            let core = self.replay.core();
            let path = self.out.join(format!("at-{}.nvs", core.tick()));
            match crate::save::write_atomic(&path, &crate::save::encode(core.world())) {
                Ok(()) => eprintln!("nova-server replay: {}", self.where_now(&format!("wrote {} at {at}", path.display()))),
                Err(e) => eprintln!("nova-server replay: cannot write {}: {e}", path.display()),
            }
        }
        true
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
            let Ok(addr) = listener.local_addr() else { return ExitCode::from(EXIT_FAILED) };
            let token = crate::net::random_hex();
            let instance = crate::net::random_hex();
            // As a live server's announcement, with the one channel served.
            let announcement = serde_json::json!({
                "nova_server": {
                    "debug": addr.to_string(),
                    "token": token,
                    "pid": std::process::id(),
                    "log": self.out.join("nova-server.log").display().to_string(),
                    "build": crate::BUILD,
                    "instance": instance,
                    "dev": false,
                    "protocol": { "debug": dp::PROTOCOL },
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
                "nova-server replay: {}; the debug channel is on {addr}: nova-dbg --data-dir {}",
                self.where_now("stopped"),
                self.out.display()
            );
            let welcome = dp::Welcome { protocol: dp::PROTOCOL, build: crate::BUILD.to_string(), instance };
            let mut stopped = Stopped { run: &mut self, announcement: announcement.clone(), journal: journal.display().to_string(), off_record: false, conns: Vec::new(), next_request: 1 };
            let reason = crate::net::serve_debug_only(listener, &token, welcome, |peer, kind| stopped.request(peer, kind)).await;
            log::info!(target: "journal", "the replay stops: {reason} ({:.1} s)", start.elapsed().as_secs_f64());
            if std::fs::read_to_string(&server_json).is_ok_and(|text| text == announcement) {
                let _ = std::fs::remove_file(&server_json);
            }
            ExitCode::SUCCESS
        })
    }
}

/// A replay stopped at a point, answering the debug channel.
struct Stopped<'a> {
    run: &'a mut Run,
    announcement: String,
    journal: String,
    /// Something has been sent to it: it is no longer the recorded run.
    off_record: bool,
    /// The core's debug connections the off-record commands come on, one
    /// per debug peer, from `u64::MAX` down.
    conns: Vec<(ConnId, ConnId)>,
    /// Request ids on those connections.
    next_request: u32,
}

impl Stopped<'_> {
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
                        if !self.run.step() {
                            eprintln!("nova-server replay: {}", self.run.where_now("the journal has ended"));
                            break;
                        }
                    }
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
    /// the core's own, as the debug channel gives one to a live server. Its
    /// outputs are dropped but for its answer.
    fn control(&mut self, peer: ConnId, cmd: cp::Command) -> dp::debug_response::Kind {
        let now = self.run.replay.now();
        let core = self.run.replay.core_mut();
        let conn = match self.conns.iter().find(|(p, _)| *p == peer) {
            Some(&(_, c)) => c,
            None => {
                // Opened and welcomed as a live server's debug peer is, with
                // the recorded token.
                let c = u64::MAX - self.conns.len() as u64;
                self.conns.push((peer, c));
                core.handle(now, Input::DebugOpened(c));
                let hello = dp::Hello { protocol: dp::PROTOCOL, token: self.run.token.clone(), client: "nova-server replay".into() };
                core.handle(now, Input::Debug(c, dp::DebugRequest { id: 0, kind: Some(dp::debug_request::Kind::Hello(hello)) }));
                c
            }
        };
        let id = self.next_request;
        self.next_request += 1;
        self.off_record = true;
        let core = self.run.replay.core();
        let line = serde_json::json!({
            "tick": core.tick(),
            "ut": core.ut(),
            "kind": "control",
            "request": format!("{:?}", cmd.op),
        });
        eprintln!("nova-server replay: off the record: {line}");
        let path = self.run.out.join(OFF_RECORD);
        let written = std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| writeln!(f, "{line}"));
        if let Err(e) = written {
            eprintln!("nova-server replay: cannot write {}: {e}", path.display());
        }
        let out = self.run.replay.core_mut().handle(now, Input::Debug(conn, dp::DebugRequest { id, kind: Some(dp::debug_request::Kind::Control(cmd)) }));
        out.debug
            .into_iter()
            .find(|(c, r)| *c == conn && r.id == id)
            .and_then(|(_, r)| r.kind)
            .unwrap_or_else(|| dp::debug_response::Kind::Error("the command was taken; its answer comes after ticks a stopped replay does not run".into()))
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
