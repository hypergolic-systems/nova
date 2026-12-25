//! `nova-server`: process lifecycle (specs/architecture.md §4).
//!
//! Started by the Nova mod as a child process:
//!
//! ```text
//! nova-server --data-dir <dir> --gamedata <KSP>/GameData --definitions <KSP>/GameData/Nova/Data
//! ```
//!
//! - It binds two TCP ports (three with development commands: the debug
//!   channel, proto/nova_debug.proto) and one UDP port (the real-time
//!   channel, proto/nova_realtime.proto) of its own choosing on `--listen` (default
//!   `127.0.0.1`; never every interface) and **announces** them as one line
//!   of JSON on standard output, which the parent reads:
//!   `{"nova_server":{"control":"127.0.0.1:41873","topics":"ws://127.0.0.1:38211/topics","token":"…","log":"…",…}}`
//!   The announced addresses, and the topic URL the `Welcome` gives the mod,
//!   name the host `--advertise` (default: the listen address), for a server
//!   reached from another machine under a name of its own.
//! - It exits when the parent dies (standard input reaches end of file: the
//!   parent must start it with a pipe on stdin and keep it open), when the
//!   control client says Goodbye, when the control connection has been gone
//!   for `--linger-secs`, or on SIGTERM / SIGINT. The exit code is 0 for all
//!   of these.
//! - It writes the announcement to `<data-dir>/server.json` too, and
//!   removes it on a clean exit: how a development tool (`nova-dbg`) finds
//!   a server by its data directory.
//! - It logs JSON lines to `--log-file` (default `<data-dir>/nova-server.log`).
//! - It reads its part and resource definitions from the `*.toml` files
//!   under each `--definitions` directory (Nova's own format:
//!   `nova_server::defs`), and the parts' titles from KSP's `PART` configs
//!   under `--gamedata`. With `--gamedata` alone the definitions are those
//!   in `<gamedata>/Nova/Data`. With neither it runs on the fixture
//!   compiled into it.
//!
//! Standalone, for UI development and tests:
//!
//! ```text
//! nova-server --dev
//! ```
//!
//! Development mode uses fixed ports unless told otherwise, accepts any
//! token, build id and Origin, and runs until killed.

use std::io::Write;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::Parser;
use nova_server::catalog::Catalog;
use nova_server::core::{Config, Core};
use nova_server::net::{self, Listeners, Options, TOPICS_PATH};
use nova_server::rules::Rules;

const DEV_CONTROL_PORT: u16 = 47600;
const DEV_TOPICS_PORT: u16 = 47601;
/// 47602 is the scripted client's command port.
const DEV_DEBUG_PORT: u16 = 47603;
/// The real-time channel's UDP port with --dev.
const DEV_REALTIME_PORT: u16 = 47604;
/// Where in the data directory the announcement is written.
const SERVER_JSON: &str = "server.json";

#[derive(Parser, Debug)]
#[command(name = "nova-server", about = "Nova's simulation server", version = nova_server::BUILD, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    args: Args,
}

#[derive(clap::Subcommand, Debug)]
enum Command {
    /// Run a black-box journal again through this binary (the one that
    /// recorded it): to its end, to a point for nova-dbg (--until), writing
    /// saves at a point (--save-at).
    Replay(nova_server::journal::cli::ReplayArgs),
}

#[derive(clap::Args, Debug)]
struct Args {
    /// Run standalone: fixed ports, no token or Origin checks, never exits on
    /// its own.
    #[arg(long)]
    dev: bool,
    /// Accept the development and test commands (DevPlace: put a vessel
    /// straight into an orbit or onto a surface). Also switched on by
    /// NOVA_DEV_COMMANDS=1 in the environment, and always on with --dev.
    #[arg(long)]
    dev_commands: bool,
    /// Relax the game's rules for test flights: a kerbal lost in a crash
    /// is available again instead of dead, and the dead of a game that is
    /// loaded live again. Changes the rules only: it does not switch on
    /// --dev-commands, nor they it.
    #[arg(long)]
    debug: bool,
    /// Run the clock's ticks as fast as the core takes them, not at the
    /// wall clock's pace (tests and the harness).
    #[arg(long)]
    fast_clock: bool,
    /// TESTS ONLY (needs --dev or --dev-commands). Tick only for the
    /// client's samples: one tick for each tick it has sent a sample for and
    /// not yet run, at once, and none while ground the server asked for has
    /// not come (the clock moves when the client moves it). A client that
    /// leaves a request for ground unanswered, or whose answer is refused,
    /// freezes the clock until the request expires, which it never does
    /// without ticks.
    #[arg(long)]
    lockstep: bool,
    /// Where saves and the log live.
    #[arg(long, default_value = "nova-data")]
    data_dir: PathBuf,
    /// KSP's GameData directory: its PART configs say which parts exist
    /// (until KSP reports that itself) and what they are called.
    #[arg(long)]
    gamedata: Option<PathBuf>,
    /// A directory of Nova's definition files (*.toml, any depth): parts,
    /// resources, extracted attach nodes. Repeatable. Default:
    /// <gamedata>/Nova/Data; with no --gamedata either, the fixture
    /// definitions compiled in.
    #[arg(long = "definitions")]
    definitions: Vec<PathBuf>,
    /// The one address both channels listen on.
    #[arg(long, default_value_t = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))]
    listen: std::net::IpAddr,
    /// The host the announcement and the Welcome name for both channels, for
    /// a client on another machine. Default: the listen address.
    #[arg(long)]
    advertise: Option<String>,
    /// Control-channel port on the listen address. Default: any free port (47600 with --dev).
    #[arg(long)]
    control_port: Option<u16>,
    /// Topic-channel port on the listen address. Default: any free port (47601 with --dev).
    #[arg(long)]
    topics_port: Option<u16>,
    /// Debug-channel port on the listen address, opened only with
    /// development commands. Default: any free port (47603 with --dev).
    #[arg(long)]
    debug_port: Option<u16>,
    /// Real-time channel's UDP port on the listen address. Default: any
    /// free port (47604 with --dev).
    #[arg(long)]
    realtime_port: Option<u16>,
    /// Token both channels require. Default: random.
    #[arg(long)]
    token: Option<String>,
    /// Log file. Default: <data-dir>/nova-server.log.
    #[arg(long)]
    log_file: Option<PathBuf>,
    /// error, warn, info, debug or trace.
    #[arg(long, default_value = "info")]
    log_level: log::LevelFilter,
    /// Also write log lines to standard error.
    #[arg(long)]
    log_stderr: bool,
    /// An Origin allowed to open the topic channel, besides pages served from
    /// this machine. Repeatable.
    #[arg(long = "allow-origin")]
    allow_origin: Vec<String>,
    /// Seconds to wait for the control client to reconnect before exiting.
    #[arg(long, default_value_t = 10.0)]
    linger_secs: f64,
    /// Do not treat end of file on standard input as the parent dying.
    #[arg(long)]
    no_parent_watch: bool,
    /// Also write the announcement to this file (atomically).
    #[arg(long)]
    announce_file: Option<PathBuf>,
    /// Worker threads for the resource simulations: 0 for one per physical core, 1
    /// to simulate on the main thread alone. Results are the same for any
    /// number.
    #[arg(long, default_value_t = 0, env = "NOVA_SIM_THREADS")]
    sim_threads: usize,
    /// Record the black box's journals in <data-dir>/journal (only ever with
    /// development commands): every input from each load on.
    #[arg(long, value_enum, default_value_t = Journal::On)]
    journal: Journal,
    /// Whose ground vessels stand on: `nova`, the server's own on the bodies
    /// Nova has planets for (nova-terrain), told to the client in Welcome; or
    /// `ksp`, stock's, the quads KSP is asked for. Empty is `nova`.
    #[arg(long, value_parser = terrain, default_value = "nova", env = "NOVA_TERRAIN")]
    terrain: Terrain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Terrain {
    Ksp,
    Nova,
}

/// NOVA_TERRAIN set but empty is not set, as KSP reads it.
fn terrain(value: &str) -> Result<Terrain, String> {
    match value {
        "" | "nova" => Ok(Terrain::Nova),
        "ksp" => Ok(Terrain::Ksp),
        _ => Err("it is ksp or nova".into()),
    }
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
enum Journal {
    On,
    Off,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let args = match cli.command {
        Some(Command::Replay(replay)) => return nova_server::journal::cli::run(replay),
        None => cli.args,
    };
    let start = Instant::now();
    let started = std::time::SystemTime::now();

    let log_path = args.log_file.clone().unwrap_or_else(|| args.data_dir.join("nova-server.log"));
    let log_path = std::path::absolute(&log_path).unwrap_or(log_path);
    if let Err(e) = nova_server::logging::init(&log_path, args.log_level, args.log_stderr, start) {
        eprintln!("nova-server: cannot open log file {}: {e}", log_path.display());
        return ExitCode::from(2);
    }
    // A panic is a bug; make sure it reaches the log the player is shown.
    std::panic::set_hook(Box::new(|info| {
        log::error!(target: "server", "panic: {info}");
    }));

    // The sockets and the core share this one thread. The core's resource
    // simulations fan out from it to worker threads of their own
    // (`nova_server::pool`) and it waits for them: nothing else is
    // concurrent, and the core stays a deterministic function of its inputs.
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            log::error!(target: "server", "cannot start the runtime: {e}");
            return ExitCode::from(2);
        }
    };

    runtime.block_on(async move {
        let control_port = args.control_port.unwrap_or(if args.dev { DEV_CONTROL_PORT } else { 0 });
        let topics_port = args.topics_port.unwrap_or(if args.dev { DEV_TOPICS_PORT } else { 0 });
        let listen = args.listen;
        let dev_commands = args.dev || args.dev_commands || std::env::var("NOVA_DEV_COMMANDS").is_ok_and(|v| v == "1");
        // The lockstep clock is for tests: a player's server never has it.
        if args.lockstep && !dev_commands {
            log::error!(target: "server", "--lockstep needs --dev or --dev-commands: it is for tests");
            eprintln!("nova-server: --lockstep needs --dev or --dev-commands");
            return ExitCode::from(2);
        }
        // The debug channel exists only with development commands.
        let debug_port = dev_commands.then(|| args.debug_port.unwrap_or(if args.dev { DEV_DEBUG_PORT } else { 0 }));
        if listen.is_unspecified() {
            log::error!(target: "server", "cannot listen on {listen}: that is every interface; give one address of this machine");
            return ExitCode::from(2);
        }
        let realtime_port = args.realtime_port.unwrap_or(if args.dev { DEV_REALTIME_PORT } else { 0 });
        let listeners = match Listeners::bind(listen, control_port, topics_port, debug_port, realtime_port).await {
            Ok(l) => l,
            Err(e) => {
                let (control, topics) = (SocketAddr::new(listen, control_port), SocketAddr::new(listen, topics_port));
                let debug = debug_port.map_or(String::new(), |p| format!(" / {}", SocketAddr::new(listen, p)));
                log::error!(target: "server", "cannot bind {control} / {topics}{debug} / UDP {}: {e}", SocketAddr::new(listen, realtime_port));
                return ExitCode::from(2);
            }
        };
        let debug_addr = listeners.debug.as_ref().and_then(|l| l.local_addr().ok());
        let Ok(realtime_addr) = listeners.realtime.local_addr() else { return ExitCode::from(2) };
        let (control_addr, topics_addr) = match (listeners.control.local_addr(), listeners.topics.local_addr()) {
            (Ok(c), Ok(t)) => (c, t),
            _ => return ExitCode::from(2),
        };

        let token = args.token.clone().unwrap_or_else(|| if args.dev { String::new() } else { net::random_hex() });
        let instance = net::random_hex();
        // What a client is told to connect to: the advertised host (an
        // address of this machine reachable from the client) and the ports
        // actually bound.
        let host = args.advertise.clone().unwrap_or_else(|| listen.to_string());
        let host = if host.parse::<std::net::Ipv6Addr>().is_ok() { format!("[{host}]") } else { host };
        let control = format!("{host}:{}", control_addr.port());
        let topics_url = format!("ws://{host}:{}{TOPICS_PATH}", topics_addr.port());
        let mut announcement = serde_json::json!({
            "nova_server": {
                "control": control,
                "topics": topics_url,
                "realtime": format!("{host}:{}", realtime_addr.port()),
                "token": token,
                "pid": std::process::id(),
                "log": log_path.display().to_string(),
                "build": nova_server::BUILD,
                "instance": instance,
                "dev": args.dev,
                "protocol": {
                    "control": nova_proto::control::PROTOCOL,
                    "topics": nova_proto::topics::PROTOCOL,
                    "debug": nova_proto::debug::PROTOCOL,
                },
            }
        });
        if let Some(addr) = debug_addr {
            announcement["nova_server"]["debug"] = serde_json::Value::String(format!("{host}:{}", addr.port()));
        }
        let announcement = announcement.to_string();

        log::info!(
            target: "server",
            "nova-server {} started: listening on {control_addr} and {topics_addr}{}, real-time UDP on {realtime_addr}, control {control}, topics {topics_url}, data {}, dev {}",
            nova_server::BUILD,
            debug_addr.map_or(String::new(), |a| format!(", debug channel on {a}")),
            args.data_dir.display(),
            args.dev
        );
        let rules = if args.debug { Rules::debug() } else { Rules::default() };
        if !rules.relaxed().is_empty() {
            log::warn!(target: "server", "--debug: the game's rules are relaxed: {}", rules.relaxed().join(", "));
        }
        // Before the announcement on stdout: whoever reads that may look
        // for the file at once.
        let server_json = args.data_dir.join(SERVER_JSON);
        if let Err(e) = nova_server::save::write_atomic(&server_json, announcement.as_bytes()) {
            // Only tools look for it: the game goes on.
            log::warn!(target: "server", "cannot write {}: {e}", server_json.display());
        }
        {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{announcement}");
            let _ = out.flush();
        }
        if let Some(path) = &args.announce_file {
            if let Err(e) = nova_server::save::write_atomic(path, announcement.as_bytes()) {
                log::error!(target: "server", "cannot write {}: {e}", path.display());
                return ExitCode::from(2);
            }
        }

        // After the announcement, so that the parent is not kept waiting;
        // a client that connects meanwhile waits in the listener's queue.
        // The model files the catalogue read stay parsed for KSP's reports
        // (`net::run`); the built-in catalogue's are compiled in.
        let (catalog, meshes) = if args.gamedata.is_none() && args.definitions.is_empty() {
            (Catalog::builtin().clone(), nova_server::meshes::MeshLibrary::new(None))
        } else {
            let began = Instant::now();
            let definitions = match (&args.gamedata, args.definitions.is_empty()) {
                (Some(gamedata), true) => vec![gamedata.join("Nova").join("Data")],
                _ => args.definitions.clone(),
            };
            let (catalog, meshes) = Catalog::from_dirs_keeping(args.gamedata.as_deref(), &definitions);
            log::info!(
                target: "install",
                "read the definitions in {}: {} parts simulated ({} stand-ins), {} resources, {} crafts, in {:.0} ms",
                catalog.origin(),
                catalog.parts().count(),
                catalog.parts().filter(|p| p.stand_in).count(),
                catalog.resources().count(),
                catalog.crafts().count(),
                began.elapsed().as_secs_f64() * 1000.0
            );
            // Not fatal here: no game starts while a definition is wrong,
            // and that refusal is where the player is told.
            for problem in catalog.problems() {
                log::error!(target: "install", "{problem}");
            }
            // Warnings wait for KSP's report where one is coming: what KSP
            // loaded, not what the config files say, settles them.
            if args.dev {
                for warning in catalog.warnings() {
                    log::warn!(target: "install", "{warning}");
                }
            }
            (catalog, meshes)
        };
        // The black box (development commands only): this run's journals,
        // and the previous run's kept beside them.
        let journal = dev_commands && args.journal == Journal::On;
        let recorder = journal.then(|| {
            let dir = args.data_dir.join("journal");
            let run = nova_server::journal::file::run_name(started, std::process::id());
            nova_server::journal::file::prune(&dir, &run);
            log::info!(target: "journal", "recording journals of run {run} in {}", dir.display());
            nova_server::journal::Recorder::stamped_by_sink(nova_server::journal::FileSink::start(dir, run))
        });
        let mut core = Core::with_catalog(
            Config {
                data_dir: args.data_dir.clone(),
                dev: args.dev,
                dev_commands,
                token,
                build: nova_server::BUILD.to_string(),
                instance,
                topics_url,
                log_path: log_path.display().to_string(),
                journal,
                nova_terrain: args.terrain == Terrain::Nova,
                rules,
            },
            catalog,
        );
        // The launch sites' scenery KSP sent an earlier server, so that
        // their buildings are there from the first tick (architecture §5.10).
        nova_server::scenery_cache::load_into(&mut core);
        core.set_announcement(announcement.clone());
        core.set_realtime_port(realtime_addr.port());
        core.set_sim_workers(args.sim_threads);
        log::info!(target: "server", "terrain: {}", if args.terrain == Terrain::Nova { "Nova's own" } else { "KSP's (--terrain ksp)" });
        if args.terrain == Terrain::Nova && args.sim_threads == 1 {
            log::warn!(target: "server", "--sim-threads 1 with Nova's own terrain: with no other thread to make ground ahead, a tick makes it all, some 20 ms a patch, and will run long");
        }
        core.set_lockstep(args.lockstep);
        log::info!(target: "server", "resource simulations on {} worker thread(s)", core.sim_workers());
        let opts = Options {
            dev: args.dev,
            allowed_origins: args.allow_origin.clone(),
            linger: Duration::from_secs_f64(args.linger_secs.clamp(0.0, 86_400.0)),
            watch_stdin: !args.dev && !args.no_parent_watch,
            data_dir: args.data_dir.clone(),
            fast_clock: args.fast_clock,
            lockstep: args.lockstep,
        };
        let reason = net::run(core, listeners, opts, meshes, start, recorder).await;
        log::info!(target: "server", "stopping: {reason}");
        if let Some(path) = &args.announce_file {
            let _ = std::fs::remove_file(path);
        }
        // Only if it is still this server's: another may have started on
        // the same data directory since.
        if std::fs::read_to_string(&server_json).is_ok_and(|text| text == announcement) {
            let _ = std::fs::remove_file(&server_json);
        }
        ExitCode::SUCCESS
    })
}
