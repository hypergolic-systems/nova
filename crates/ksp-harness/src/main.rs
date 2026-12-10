use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use ksp_harness::cond::Cond;
use ksp_harness::driver::Driver;
use ksp_harness::process::{ksp_log_problems, running_ksp_pids, tail, Ksp, LaunchOptions};
use ksp_harness::scenario::{self, RunOptions};
use ksp_harness::{scenarios, DEFAULT_PORT};
use serde_json::{json, Map, Value};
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
    /// KSP install directory.
    #[arg(long, global = true, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../../game"))]
    ksp_dir: PathBuf,
    /// Directory for Player.log, KSP's stdout and the instance record.
    #[arg(long, global = true, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/ksp-harness"))]
    run_dir: PathBuf,
    /// Driver TCP port on 127.0.0.1.
    #[arg(long, global = true, default_value_t = DEFAULT_PORT)]
    port: u16,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Boot KSP, run a scenario, quit KSP. Exit code 0 on pass, 1 on fail.
    Run {
        scenario: String,
        /// Use the instance from `start` instead of booting, and leave it running.
        #[arg(long)]
        attach: bool,
        /// Do not fail on errors/exceptions logged during the scenario.
        #[arg(long)]
        allow_log_errors: bool,
    },
    /// List scenarios.
    List,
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
    let launch = |detach| LaunchOptions { ksp_dir: cli.ksp_dir.clone(), run_dir: cli.run_dir.clone(), port: cli.port, detach };
    let connect = || -> Result<Driver> {
        let port = Ksp::attach(&cli.run_dir).map(|k| k.port).unwrap_or(cli.port);
        Driver::connect(port)
    };
    match cli.command {
        Command::List => {
            for s in scenarios::ALL {
                println!("{:10} {}", s.name, s.about);
            }
            Ok(true)
        }
        Command::Run { scenario, attach, allow_log_errors } => {
            let Some(scn) = scenarios::find(&scenario) else {
                bail!("unknown scenario '{scenario}' (see `ksp-harness list`)");
            };
            scenario::run(scn, &RunOptions { launch: launch(false), attach, allow_log_errors })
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
            let stray = running_ksp_pids();
            if !stray.is_empty() {
                bail!("KSP processes not started by this harness are still running: {stray:?}");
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
