use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use ksp_harness::cond::Cond;
use ksp_harness::driver::Driver;
use ksp_harness::process::{FASTBOOT_ENV, ksp_log_problems, running_ksp_pids, tail, Ksp, LaunchOptions};
use ksp_harness::flight::mission::{self, phase::Phase};
use ksp_harness::flight::{Over, Settings};
use ksp_harness::scenario::{self, Install, Job, Run, RunOptions};
use ksp_harness::{runner, scenarios, AUTO_PORT};
use serde_json::{json, Map, Value};
use ksp_harness::clone::{clone_install, parts_in_craft, CloneOptions};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// Headless KSP-in-the-loop test harness.
///
/// `run <scenario>` boots KSP, runs a scripted check and exits non-zero on
/// failure. `start` / `cmd` / `wait` / `stop` drive one long-lived instance
/// interactively.
#[derive(Parser)]
#[command(name = "ksp-harness", version)]
struct Cli {
    /// KSP install directory. One instance per install; instances of
    /// different installs run side by side.
    #[arg(long, global = true, env = "KSP_HARNESS_KSP_DIR", default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../../game"))]
    ksp_dir: PathBuf,
    /// Directory for Player.log, KSP's stdout and the instance record.
    /// Each concurrently running instance needs its own.
    #[arg(long, global = true, env = "KSP_HARNESS_RUN_DIR", default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/ksp-harness"))]
    run_dir: PathBuf,
    /// Driver TCP port on 127.0.0.1 for a new instance; 0 picks a free one.
    /// Commands addressing a running instance read its port from the run directory.
    #[arg(long, global = true, env = "KSP_HARNESS_PORT", default_value_t = AUTO_PORT)]
    port: u16,
    /// Test-only start-up shortcuts for a new instance, comma-separated:
    /// stub-textures, frame-budget=<s>, bg-priority. Each trades fidelity
    /// for boot time; see plugins/Nova.TestDriver/FastBoot.cs.
    #[arg(long, global = true, env = "KSP_HARNESS_FAST_BOOT", default_value = "")]
    fast_boot: String,
    /// Extra environment for a new instance, NAME=VALUE (repeatable).
    #[arg(long = "ksp-env", global = true, value_name = "NAME=VALUE")]
    ksp_env: Vec<String>,
    /// Extra command-line argument for a new instance (repeatable).
    #[arg(long = "ksp-arg", global = true, allow_hyphen_values = true)]
    ksp_arg: Vec<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run scenarios and suites (`landing/flat`, `viewer`), each where it
    /// needs to be run: flights with no KSP, the others in test installs made
    /// for them, one KSP for all with the same needs. Exit code 0 if none
    /// fails.
    Scenario {
        #[arg(required = true)]
        scenarios: Vec<String>,
        /// Fly flights with KSP in the loop.
        #[arg(long)]
        ksp: bool,
        /// The ground flights with no KSP are flown over: real ground kept
        /// from a KSP run, the synthetic one, or real if there is some.
        #[arg(long, value_enum, default_value = "any")]
        ground: Over,
        /// Run each this many times, in one KSP.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u16).range(1..))]
        repeat: u16,
        /// Use the test installs as they are, without making them again.
        #[arg(long)]
        no_install: bool,
        /// Do not fail on errors/exceptions logged during a scenario.
        #[arg(long)]
        allow_log_errors: bool,
        /// Put a network between KSP and its server: the harness starts the
        /// install's nova-server itself, and both the control and the
        /// real-time channel take this round trip, milliseconds.
        #[arg(long, value_name = "MS")]
        rtt_ms: Option<f64>,
    },
    /// Make a test install again (stock, pruned, aero, full) and say where
    /// it is.
    Install {
        #[arg(value_parser = Install::ALL.map(Install::name))]
        install: String,
    },
    /// Boot the KSP of --ksp-dir, run the scenarios in it one after another
    /// (back to the main menu in between), quit it. The install and its
    /// environment are the caller's; `scenario` sees to them itself.
    Run {
        #[arg(required = true)]
        scenarios: Vec<String>,
        /// Use the instance from `start` instead of booting, and leave it running.
        #[arg(long)]
        attach: bool,
        /// Do not fail on errors/exceptions logged during the scenario.
        #[arg(long)]
        allow_log_errors: bool,
        /// Print the phase-by-phase boot profile (wall, frames, CPU).
        #[arg(long)]
        boot_profile: bool,
    },
    /// One touchdown on level ground with no KSP, with one thing about it
    /// changed, and what the ground then does: for finding what makes it
    /// misbehave. It judges nothing (`landing/flat` does).
    Touchdown {
        #[command(flatten)]
        touch: ksp_harness::flight::probe::Touch,
        #[arg(long, value_enum, default_value = "any")]
        ground: Over,
        /// Fly without these of the kept world: with the synthetic one's.
        #[arg(long, value_enum, value_delimiter = ',')]
        without: Vec<ksp_harness::flight::Kept>,
        /// A new directory for the server's files and the trace.
        #[arg(long)]
        out: PathBuf,
    },
    /// Keep the real ground a KSP run's journals hold, for flights with no
    /// KSP (stock's data: it stays under target/), and say what is there.
    KeepGround {
        #[arg(required = true)]
        journals: Vec<PathBuf>,
    },
    /// Fly the mission to the Mun on from a phase's save (every run leaves
    /// one at each phase's start, `mission-<phase>.nvs`), with no KSP. A
    /// save the phase cannot begin from is refused before anything is flown.
    /// Exit code 0 if everything held.
    Mission {
        #[arg(long, value_enum)]
        from: Phase,
        #[arg(long)]
        save: PathBuf,
    },
    /// List scenarios, by suite.
    List,
    /// Make a derived install at DIR: symlinks into --ksp-dir plus its own
    /// logs, settings and saves. Clones run side by side with the base and
    /// each other, and can leave out content to boot faster.
    Clone {
        dir: PathBuf,
        /// Leave out the expansions (GameData/SquadExpansion).
        #[arg(long)]
        no_expansions: bool,
        /// Leave out the in-game manual (GameData/Squad/KSPedia).
        #[arg(long)]
        no_kspedia: bool,
        /// Keep only these stock parts (comma-separated names), plus the
        /// ones KSP needs itself (kerbals, flag, asteroids).
        #[arg(long, value_delimiter = ',')]
        keep_parts: Vec<String>,
        /// Keep only the parts these craft files use (comma-separated or
        /// repeated; a stock craft name under Ships/VAB or Ships/SPH, or a
        /// path to a .craft). Adds to --keep-parts.
        #[arg(long, value_delimiter = ',')]
        keep_craft: Vec<String>,
        /// Replace an existing clone at DIR.
        #[arg(long)]
        force: bool,
    },
    /// Boot a detached headless KSP and wait for the main menu.
    Start {
        /// Return as soon as the driver answers, without waiting for the main menu.
        #[arg(long)]
        no_wait: bool,
    },
    /// Quit the instance started by `start` (kills it if it will not quit).
    Stop,
    /// Print the driver's status document.
    Status,
    /// Send one driver command. Arguments are key=value (values parsed as
    /// JSON when possible) or a single JSON object. `cmd help` lists commands.
    Cmd {
        name: String,
        args: Vec<String>,
    },
    /// Block until every condition holds over `status`, e.g.
    /// `wait scene==FLIGHT flight_ready==true 'vessel.altitude>500'`.
    Wait {
        #[arg(required = true)]
        conds: Vec<Cond>,
        /// Seconds before giving up (exit code 1).
        #[arg(long, default_value_t = 120)]
        timeout: u64,
    },
    /// Errors and exceptions: those captured by the driver, plus [ERR]/[EXC]
    /// lines in KSP.log. Works on a dead instance's logs too.
    Log {
        /// Only driver entries after this sequence number.
        #[arg(long, default_value_t = 0)]
        since: u64,
        /// Also print the last N lines of Player.log.
        #[arg(long, default_value_t = 0)]
        tail: usize,
    },
}

fn parse_args(args: &[String]) -> Result<Value> {
    if let [single] = args {
        if single.trim_start().starts_with('{') {
            return serde_json::from_str(single).context("parsing JSON arguments");
        }
    }
    let mut map = Map::new();
    for arg in args {
        let Some((key, value)) = arg.split_once('=') else { bail!("argument '{arg}' is not key=value") };
        let value = serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.to_string()));
        map.insert(key.to_string(), value);
    }
    Ok(Value::Object(map))
}

fn print_json(value: &Value) {
    println!("{}", serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string()));
}

fn main() -> ExitCode {
    match real_main() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

/// Ok(true) = success, Ok(false) = the check failed (exit 1), Err = the
/// harness itself could not do what was asked (exit 2).
fn real_main() -> Result<bool> {
    let cli = Cli::parse();
    let mut env = Vec::new();
    if !cli.fast_boot.is_empty() {
        env.push((FASTBOOT_ENV.to_string(), cli.fast_boot.clone()));
    }
    for pair in &cli.ksp_env {
        let Some((name, value)) = pair.split_once('=') else { bail!("--ksp-env '{pair}' is not NAME=VALUE") };
        env.push((name.to_string(), value.to_string()));
    }
    let launch = |detach| LaunchOptions {
        ksp_dir: cli.ksp_dir.clone(),
        run_dir: cli.run_dir.clone(),
        port: cli.port,
        env: env.clone(),
        args: cli.ksp_arg.clone(),
        detach,
    };
    let connect = || -> Result<Driver> {
        match Ksp::attach(&cli.run_dir) {
            Ok(ksp) => Driver::connect(ksp.port),
            Err(_) if cli.port != AUTO_PORT => Driver::connect(cli.port),
            Err(e) => Err(e),
        }
    };
    match cli.command {
        Command::Touchdown { touch, ground, without, out } => {
            ksp_harness::flight::probe::run(&Settings { base: cli.ksp_dir.clone(), over: ground, without }, &touch, out)?;
            Ok(true)
        }
        Command::KeepGround { journals } => {
            ksp_harness::flight::keep_ground(&journals)?;
            Ok(true)
        }
        Command::Mission { from, save } => mission::fly_from(from, &save),
        Command::List => {
            let mut all: Vec<_> = scenarios::all().into_iter().collect();
            // By suite, each where its first scenario stands.
            let place = |suite: &str| scenarios::all().into_iter().position(|s| s.suite() == suite);
            all.sort_by_key(|s| place(s.suite()));
            let mut suite = "";
            for s in all {
                if s.suite() != suite {
                    suite = s.suite();
                    println!("\n{suite}");
                }
                let runs_in = match s.run {
                    Run::Flight(_) | Run::Mission(_) => " [no KSP needed]",
                    Run::Ksp(_) => "",
                };
                let blocked = s.blocked_by.map_or(String::new(), |issue| format!(" [blocked by #{issue}]"));
                println!("  {:22}{runs_in}{blocked} {}", s.name, s.about);
            }
            Ok(true)
        }
        Command::Scenario { scenarios: names, ksp, ground, repeat, no_install, allow_log_errors, rtt_ms } => {
            let selected = ksp_harness::plan::select(&names, &scenarios::all().collect::<Vec<_>>())?;
            runner::run(
                &selected,
                &runner::Options {
                    base: cli.ksp_dir.clone(),
                    ksp,
                    repeat: repeat.into(),
                    no_install,
                    allow_log_errors,
                    rtt_s: rtt_ms.map(|ms| ms / 1e3),
                    flight: Settings { base: cli.ksp_dir.clone(), over: ground, without: Vec::new() },
                },
            )
        }
        Command::Install { install } => {
            let install = Install::ALL.into_iter().find(|i| i.name() == install).context("no such install")?;
            println!("{}", ksp_harness::install::prepare(install, &cli.ksp_dir)?.display());
            Ok(true)
        }
        Command::Clone { dir, no_expansions, no_kspedia, keep_parts, keep_craft, force } => {
            let mut keep: BTreeSet<String> = keep_parts.into_iter().collect();
            for craft in &keep_craft {
                let path = if craft.ends_with(".craft") {
                    PathBuf::from(craft)
                } else {
                    let stock = |facility: &str| cli.ksp_dir.join("Ships").join(facility).join(format!("{craft}.craft"));
                    if stock("VAB").is_file() { stock("VAB") } else { stock("SPH") }
                };
                keep.extend(parts_in_craft(&path)?);
            }
            let pruned = !keep.is_empty();
            let report = clone_install(&CloneOptions {
                from: cli.ksp_dir.clone(),
                to: dir.clone(),
                no_expansions,
                no_kspedia,
                keep_parts: pruned.then_some(keep),
                force,
            })?;
            println!("cloned {} -> {}", cli.ksp_dir.display(), dir.display());
            println!("  {} symlinks, {:.1} MB copied", report.symlinks, report.copied_bytes as f64 / 1e6);
            if pruned {
                println!(
                    "  parts: kept {}, dropped {} ({} directories left out)",
                    report.parts_kept, report.parts_dropped, report.part_dirs_dropped
                );
            }
            Ok(true)
        }
        Command::Run { scenarios: names, attach, allow_log_errors, boot_profile } => {
            let mut jobs = Vec::new();
            for name in &names {
                let Some(scenario) = scenarios::find(name) else {
                    bail!("unknown scenario '{name}' (see `ksp-harness list`)");
                };
                println!("=== scenario {}: {}", scenario.name, scenario.about);
                jobs.push(Job { scenario, repeat: 1, dir: cli.run_dir.join("results").join(name) });
            }
            let results = scenario::run_in_ksp(&jobs, &RunOptions { launch: launch(false), attach, allow_log_errors, boot_profile })?;
            Ok(scenario::summarise(&jobs, &results))
        }
        Command::Start { no_wait } => {
            let started = Instant::now();
            let mut ksp = Ksp::launch(&launch(true))?;
            println!("KSP pid {} port {}", ksp.pid, ksp.port);
            println!("Player.log: {}", ksp.player_log().display());
            println!("KSP.log:    {}", ksp.ksp_log().display());
            let ready = (|| -> Result<()> {
                let mut driver = Driver::connect_retry(ksp.port, Duration::from_secs(180), || ksp.check_alive())?;
                println!("driver up after {:.1}s", started.elapsed().as_secs_f64());
                if !no_wait {
                    driver.wait(&["scene==MAINMENU", "transitioning==false"], 600)?;
                    println!("main menu after {:.1}s", started.elapsed().as_secs_f64());
                }
                Ok(())
            })();
            if let Err(e) = ready {
                ksp.kill();
                return Err(e.context("KSP did not become ready; killed it"));
            }
            Ok(true)
        }
        Command::Stop => {
            match Ksp::attach(&cli.run_dir) {
                Ok(mut ksp) => {
                    let mut driver = Driver::connect(ksp.port).ok();
                    let pid = ksp.pid;
                    ksp.shutdown(driver.as_mut(), Duration::from_secs(20));
                    println!("stopped KSP pid {pid}");
                }
                Err(e) => println!("{e:#}"),
            }
            let ksp_dir = cli.ksp_dir.canonicalize().unwrap_or(cli.ksp_dir.clone());
            let stray = running_ksp_pids(&ksp_dir);
            if !stray.is_empty() {
                bail!("KSP processes not recorded in {} are still running from {}: {stray:?}", cli.run_dir.display(), ksp_dir.display());
            }
            Ok(true)
        }
        Command::Status => {
            print_json(&connect()?.status()?);
            Ok(true)
        }
        Command::Cmd { name, args } => {
            print_json(&connect()?.call(&name, parse_args(&args)?)?);
            Ok(true)
        }
        Command::Wait { conds, timeout } => {
            let started = Instant::now();
            match connect()?.wait_for(&conds, Duration::from_secs(timeout)) {
                Ok(_) => {
                    println!("ok after {:.1}s", started.elapsed().as_secs_f64());
                    Ok(true)
                }
                Err(e) => {
                    eprintln!("{e:#}");
                    Ok(false)
                }
            }
        }
        Command::Log { since, tail: tail_lines } => {
            let player_log = cli.run_dir.canonicalize().unwrap_or(cli.run_dir.clone()).join("Player.log");
            let ksp_log = cli.ksp_dir.canonicalize().unwrap_or(cli.ksp_dir.clone()).join("KSP.log");
            println!("Player.log: {}", player_log.display());
            println!("KSP.log:    {}", ksp_log.display());
            match connect().and_then(|mut d| d.call("log", json!({"since": since, "limit": 200}))) {
                Ok(log) => {
                    println!("driver counters: {}", log["counts"]);
                    for e in log["entries"].as_array().into_iter().flatten() {
                        println!("#{} [{}] {}", e["seq"], e["type"].as_str().unwrap_or("?"), e["message"].as_str().unwrap_or(""));
                        for line in e["stack"].as_str().unwrap_or("").lines().take(6) {
                            println!("      {line}");
                        }
                    }
                }
                Err(e) => println!("driver not reachable ({e}); showing log files only"),
            }
            let problems = ksp_log_problems(&ksp_log);
            println!("KSP.log: {} [ERR]/[EXC] line(s)", problems.len());
            for (line, text) in &problems {
                println!("  {line}: {text}");
            }
            if tail_lines > 0 {
                println!("--- last {tail_lines} lines of Player.log");
                println!("{}", tail(&player_log, tail_lines));
            }
            Ok(problems.is_empty())
        }
    }
}
