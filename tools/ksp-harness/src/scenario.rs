//! What a scenario is, what it says about a run ([`Report`], [`Verdict`]),
//! and the running of a list of them in one KSP ([`run_in_ksp`]). Which KSP,
//! and which scenarios share one, is [`crate::plan`]'s and
//! [`crate::runner`]'s.

use crate::driver::{Driver, WaitTimeout};
use crate::flight::mission::Mission;
use crate::flight::Flight;
use crate::process::{ksp_log_problems, Ksp, LaunchOptions};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// One scripted check, `suite/name`.
pub struct Scenario {
    pub name: &'static str,
    pub about: &'static str,
    /// The KSP it runs in; for a flight, the one `--ksp` flies it in.
    pub needs: Needs,
    /// The GitHub issue whose fault its judged checks are known to find
    /// ([`Report::judge`]). It still runs: see [`verdict`].
    pub blocked_by: Option<u32>,
    pub run: Run,
}

#[derive(Clone, Copy)]
pub enum Run {
    /// About KSP itself: needs one.
    Ksp(fn(&mut Ctx) -> Result<()>),
    /// A flight, on whichever backend was asked for ([`crate::flight`]).
    Flight(fn(&mut Flight) -> Result<()>),
    /// A mission, or a part of one, on Nova's own ground: never with KSP
    /// ([`crate::flight::mission`]).
    Mission(fn(&mut Mission) -> Result<()>),
}

impl Scenario {
    /// The rest of a scenario that runs in KSP, for `..`.
    pub const fn ksp(needs: Needs, run: fn(&mut Ctx) -> Result<()>) -> Scenario {
        Scenario { name: "", about: "", needs, blocked_by: None, run: Run::Ksp(run) }
    }

    /// The rest of a flight, for `..`. Over KSP's ground, whichever way it is
    /// flown: a flight finds its landing place in KSP's quads, kept or
    /// synthetic ones without a KSP ([`crate::flight`]).
    pub const fn flight(run: fn(&mut Flight) -> Result<()>) -> Scenario {
        Scenario { name: "", about: "", needs: Needs::STOCKS_GROUND, blocked_by: None, run: Run::Flight(run) }
    }

    /// The rest of a mission, for `..`. It needs nothing of a KSP.
    pub const fn mission(run: fn(&mut Mission) -> Result<()>) -> Scenario {
        Scenario { name: "", about: "", needs: Needs::PRUNED, blocked_by: None, run: Run::Mission(run) }
    }

    pub fn suite(&self) -> &'static str {
        self.name.split_once('/').map_or(self.name, |(suite, _)| suite)
    }
}

/// The test install a scenario runs on ([`crate::install`] makes them).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Install {
    /// Stock KSP without the expansions and with the Jumping Flea's parts
    /// only; no Nova.Client.
    Stock,
    /// The stock parts of the fixture crafts and of the rocket to the Mun, and
    /// stock's other landing legs and parachutes (`NOVA_PARTS` in
    /// `install.rs`), and Nova.Client with the definitions of those.
    Pruned,
    /// The same parts, in an install of the aero suite's own.
    Aero,
    /// The whole of stock and every definition Nova ships.
    Full,
}

/// Something made before the KSP starts, and there while it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Before {
    Nothing,
    /// Nova's definitions with one more file, for a part KSP does not have
    /// (NOVA_DEFINITIONS names them).
    MissingPartDefinitions,
    /// A server the harness runs, which the mod attaches to
    /// (NOVA_SERVER_ATTACH, NOVA_SERVER_TOKEN).
    AttachedServer,
    /// The same, on KSP's ground, which the mod is not told of.
    AttachedServerOnStocksGround,
    /// Nova's terrain library gone from the install.
    NoTerrainLibrary,
    /// No launch site's scenery in the server's data directory.
    NoScenery,
    /// Scenery there, which an earlier KSP on the install sent.
    Scenery,
}

/// The KSP a scenario runs in. Scenarios with the same needs share one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs {
    pub install: Install,
    /// KSP's environment.
    pub env: &'static [(&'static str, &'static str)],
    pub before: Before,
    /// It runs in a KSP of its own, shared with no scenario.
    pub own_ksp: bool,
    /// KSP logs errors because of what it does; it checks them itself.
    pub log_errors: bool,
}

impl Needs {
    pub const STOCK: Needs = Needs { install: Install::Stock, env: &[], before: Before::Nothing, own_ksp: false, log_errors: false };
    pub const PRUNED: Needs = Needs { install: Install::Pruned, env: &[("NOVA_DEV_COMMANDS", "1")], ..Needs::STOCK };
    /// For what is about KSP's own ground. Everything else runs on Nova's,
    /// which is what a player has who sets nothing.
    pub const STOCKS_GROUND: Needs = Needs { env: &[("NOVA_DEV_COMMANDS", "1"), ("NOVA_TERRAIN", "ksp")], ..Needs::PRUNED };
    pub const AERO: Needs = Needs { install: Install::Aero, ..Needs::PRUNED };
    pub const FULL: Needs = Needs { install: Install::Full, ..Needs::PRUNED };
    /// NOVA_UI=1: the client behaves as if Nova's UI
    /// (Nova.Client.Dragonglass) were installed, hiding stock's editor
    /// toolbar, parts list and flight staging stack.
    pub const EDITOR: Needs = Needs { env: &[("NOVA_DEV_COMMANDS", "1"), ("NOVA_UI", "1")], ..Needs::FULL };
}

/// How a scenario's run came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Everything held.
    Held,
    /// It ran to its end, and something it judged did not hold.
    Judged,
    /// It did not get to its end, or a check it depends on failed.
    Broke,
}

/// What an outcome says, given the known failure the scenario is marked with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Passed,
    Failed,
    /// The fault of the issue it is blocked by: not the run's failure.
    FailedAsExpected(u32),
    /// The issue looks cured: the mark must go, so the run fails.
    PassedUnexpectedly(u32),
}

/// Only what a scenario judges can be a known failure. One that broke off
/// has not shown the fault it is marked with, and fails whatever its mark.
pub fn verdict(outcome: Outcome, blocked_by: Option<u32>) -> Verdict {
    match (outcome, blocked_by) {
        (Outcome::Held, None) => Verdict::Passed,
        (Outcome::Held, Some(issue)) => Verdict::PassedUnexpectedly(issue),
        (Outcome::Judged, Some(issue)) => Verdict::FailedAsExpected(issue),
        (Outcome::Judged, None) | (Outcome::Broke, _) => Verdict::Failed,
    }
}

impl Verdict {
    /// Whether the run may still succeed.
    pub fn ok(self) -> bool {
        matches!(self, Verdict::Passed | Verdict::FailedAsExpected(_))
    }
}

impl std::fmt::Display for Verdict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Verdict::Passed => f.write_str("PASSED"),
            Verdict::Failed => f.write_str("FAILED"),
            Verdict::FailedAsExpected(issue) => write!(f, "FAILED AS EXPECTED (blocked by #{issue})"),
            Verdict::PassedUnexpectedly(issue) => write!(f, "PASSED UNEXPECTEDLY (marked blocked by #{issue}: remove the mark)"),
        }
    }
}

/// What a scenario says as it runs: progress, measurements, checks. It is
/// written to its directory at the end (`result.json`).
pub struct Report {
    started: Instant,
    /// Where the run leaves what is needed to study it.
    pub dir: PathBuf,
    metrics: Vec<(String, String)>,
    checks: Vec<(bool, String)>,
}

impl Report {
    pub fn new(started: Instant, dir: PathBuf) -> Report {
        Report { started, dir, metrics: Vec::new(), checks: Vec::new() }
    }

    /// Progress line, timestamped from harness start.
    pub fn step(&self, msg: impl AsRef<str>) {
        println!("[{:7.1}s] {}", self.started.elapsed().as_secs_f64(), msg.as_ref());
    }

    /// Record a measurement for the end-of-run summary.
    pub fn metric(&mut self, name: &str, value: impl std::fmt::Display) {
        let value = value.to_string();
        self.step(format!("  metric {name} = {value}"));
        self.metrics.push((name.to_string(), value));
    }

    /// Assert, and stop if it does not hold; the message should state the
    /// invariant, not the outcome.
    pub fn check(&mut self, ok: bool, what: impl AsRef<str>) -> Result<()> {
        self.checks.push((ok, what.as_ref().to_string()));
        if !ok {
            bail!("check failed: {}", what.as_ref());
        }
        self.step(format!("  ok: {}", what.as_ref()));
        Ok(())
    }

    /// Judge what the scenario is there to judge: noted either way, and the
    /// scenario goes on. A failure here is what an issue may be known for.
    pub fn judge(&mut self, ok: bool, what: impl AsRef<str>) {
        self.step(format!("  {}: {}", if ok { "ok" } else { "DOES NOT HOLD" }, what.as_ref()));
        self.checks.push((ok, what.as_ref().to_string()));
    }

    /// Take in what `other` measured and judged, a flight beside this one,
    /// as `name`'s.
    pub fn take_in(&mut self, name: &str, other: Report) {
        self.metrics.extend(other.metrics.into_iter().map(|(k, v)| (format!("{name}_{k}"), v)));
        self.checks.extend(other.checks.into_iter().map(|(ok, what)| (ok, format!("{name}: {what}"))));
    }

    /// Whether everything judged so far holds.
    pub fn holds(&self) -> bool {
        self.checks.iter().all(|(ok, _)| *ok)
    }

    fn outcome(&self, result: &Result<()>) -> Outcome {
        match result {
            Err(_) => Outcome::Broke,
            Ok(()) if self.holds() => Outcome::Held,
            Ok(()) => Outcome::Judged,
        }
    }

    /// The run is over: its verdict, printed and written down.
    pub fn close(self, scenario: &Scenario, repeat: usize, backend: &str, seconds: f64, result: &Result<()>) -> Finished {
        let verdict = verdict(self.outcome(result), scenario.blocked_by);
        let document = json!({
            "scenario": scenario.name,
            "repeat": repeat,
            "backend": backend,
            "verdict": verdict.to_string(),
            "ok": verdict.ok(),
            "blocked_by": scenario.blocked_by,
            "error": result.as_ref().err().map(|e| format!("{e:#}")),
            "seconds": seconds,
            "checks": self.checks.iter().map(|(ok, what)| json!({ "ok": ok, "what": what })).collect::<Vec<_>>(),
            "metrics": self.metrics.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<_, _>>(),
        });
        let write = || -> Result<()> {
            std::fs::create_dir_all(&self.dir)?;
            std::fs::write(self.dir.join("result.json"), serde_json::to_string_pretty(&document)?)?;
            Ok(())
        };
        if let Err(e) = write() {
            println!("could not write {}: {e:#}", self.dir.join("result.json").display());
        }
        let failed = self.checks.into_iter().filter(|(ok, _)| !ok).map(|(_, what)| what).collect();
        Finished { name: scenario.name, repeat, verdict, checks: document["checks"].as_array().map_or(0, Vec::len), failed, seconds, metrics: self.metrics, dir: self.dir }
    }
}

/// A scenario that has run.
pub struct Finished {
    pub name: &'static str,
    pub repeat: usize,
    pub verdict: Verdict,
    pub checks: usize,
    /// The checks that did not hold.
    pub failed: Vec<String>,
    pub seconds: f64,
    pub metrics: Vec<(String, String)>,
    pub dir: PathBuf,
}

/// One run of one scenario: which repeat, and where it leaves its files.
pub struct Job {
    pub scenario: &'static Scenario,
    /// From 1.
    pub repeat: usize,
    pub dir: PathBuf,
}

/// What a scenario in KSP gets to work with.
pub struct Ctx<'a> {
    pub driver: &'a mut Driver,
    pub ksp: &'a mut Ksp,
    pub report: Report,
    /// Log errors the running scenario expects, by the start of their first
    /// line (`tolerate_log_error`): counted as metrics, not failures.
    tolerated: Vec<&'static str>,
}

impl Ctx<'_> {
    pub fn step(&self, msg: impl AsRef<str>) {
        self.report.step(msg);
    }

    pub fn metric(&mut self, name: &str, value: impl std::fmt::Display) {
        self.report.metric(name, value);
    }

    pub fn check(&mut self, ok: bool, what: impl AsRef<str>) -> Result<()> {
        self.report.check(ok, what)
    }

    /// A log error this scenario causes and accepts, by the start of its
    /// first line: say why where it is called.
    pub fn tolerate_log_error(&mut self, starts_with: &'static str) {
        self.tolerated.push(starts_with);
    }

    pub fn call(&mut self, cmd: &str, args: Value) -> Result<Value> {
        self.driver.call(cmd, args)
    }

    /// Wait for conditions over `status`, failing fast if KSP dies.
    pub fn wait(&mut self, conds: &[&str], timeout_secs: u64) -> Result<Value> {
        self.ksp.check_alive()?;
        let result = self.driver.wait(conds, timeout_secs);
        if result.is_err() {
            self.ksp.check_alive()?;
        }
        result
    }

    /// Let `secs` of wall-clock time pass, then return (before, after)
    /// status samples for rate measurements.
    pub fn sample_over(&mut self, secs: f64) -> Result<(Value, Value)> {
        let before = self.driver.status()?;
        std::thread::sleep(Duration::from_secs_f64(secs));
        let after = self.driver.status()?;
        Ok((before, after))
    }

    pub fn memory_metric(&mut self, label: &str) {
        if let Some((rss, peak)) = self.ksp.memory_mb() {
            self.metric(&format!("rss_mb_{label}"), format!("{rss:.0} (peak {peak:.0})"));
        }
    }
}

/// Change in a numeric status field between two samples.
pub fn delta(before: &Value, after: &Value, path: &str) -> f64 {
    let get = |v: &Value| crate::cond::lookup(v, path).and_then(Value::as_f64).unwrap_or(f64::NAN);
    get(after) - get(before)
}

pub struct RunOptions {
    pub launch: LaunchOptions,
    /// Run against the instance started by `ksp-harness start` and leave
    /// it running afterwards.
    pub attach: bool,
    /// Do not fail a scenario on errors/exceptions logged during it.
    pub allow_log_errors: bool,
    /// Print the driver's phase-by-phase boot profile at the main menu.
    pub boot_profile: bool,
}

/// Runs the jobs in order in one KSP and returns how each came out; one
/// that never ran (KSP did not start, or died) is missing. KSP is booted
/// once; between scenarios it is taken back to the main menu, which is the
/// reset every scenario starts from. Never leaves a KSP it started running;
/// with `attach` the pre-existing instance is left alone.
pub fn run_in_ksp(jobs: &[Job], opts: &RunOptions) -> Result<Vec<Finished>> {
    let started = Instant::now();
    let mut ksp = if opts.attach { Ksp::attach(&opts.launch.run_dir)? } else { Ksp::launch(&opts.launch)? };
    println!("[{:7.1}s] KSP pid {} port {}", started.elapsed().as_secs_f64(), ksp.pid, ksp.port);
    println!("           Player.log: {}", ksp.player_log().display());
    println!("           KSP.log:    {}", ksp.ksp_log().display());

    let mut results: Vec<Finished> = Vec::new();
    let mut driver_slot: Option<Driver> = None;
    let boot = (|| -> Result<()> {
        let port = ksp.port;
        let driver = driver_slot.insert(Driver::connect_retry(port, Duration::from_secs(180), || ksp.check_alive())?);
        let mut ctx = Ctx { driver, ksp: &mut ksp, report: Report::new(started, PathBuf::new()), tolerated: Vec::new() };
        if !opts.attach {
            ctx.metric("driver_up_s", format!("{:.1}", started.elapsed().as_secs_f64()));
            ctx.wait(&["scene==MAINMENU", "transitioning==false"], 600)?;
            ctx.metric("boot_to_mainmenu_s", format!("{:.1}", started.elapsed().as_secs_f64()));
            ctx.memory_metric("mainmenu");
            // CPU time is the load-independent measure of boot cost.
            let profile = ctx.call("boot_profile", json!({}))?;
            ctx.metric(
                "boot_cpu_s",
                format!("{:.1} (main thread {:.1})", profile["cpu_s"].as_f64().unwrap_or(f64::NAN), profile["main_cpu_s"].as_f64().unwrap_or(f64::NAN)),
            );
            if opts.boot_profile {
                println!("{}", profile["table"].as_str().unwrap_or(""));
            }
        }
        Ok(())
    })();
    if let Err(e) = &boot {
        println!("\n!!! KSP did not reach the main menu after {:.1}s", started.elapsed().as_secs_f64());
        println!("{e:#}");
        report_failure(e, driver_slot.as_mut(), &ksp);
    }

    if boot.is_ok() {
        for (index, job) in jobs.iter().enumerate() {
            let scenario = job.scenario;
            let scenario_started = Instant::now();
            let since = std::time::SystemTime::now();
            let driver = driver_slot.as_mut().context("no driver")?;
            let mut ctx = Ctx { driver, ksp: &mut ksp, report: Report::new(started, job.dir.clone()), tolerated: Vec::new() };
            if jobs.len() > 1 {
                ctx.step(format!("--- scenario {} ({}/{})", scenario.name, index + 1, jobs.len()));
            }
            let outcome = run_one(&mut ctx, scenario, opts.allow_log_errors || scenario.needs.log_errors);
            if let Err(e) = &outcome {
                println!("\n!!! scenario {} FAILED after {:.1}s", scenario.name, started.elapsed().as_secs_f64());
                println!("{e:#}");
                report_failure(e, Some(&mut *ctx.driver), ctx.ksp);
            }
            let evidence = server_files(&mut ctx);
            let Ctx { report, .. } = ctx;
            let finished = report.close(scenario, job.repeat, "ksp", scenario_started.elapsed().as_secs_f64(), &outcome);
            if let Some((data_dir, server)) = evidence {
                let server = (finished.verdict != Verdict::Passed).then_some(server);
                if let Err(e) = keep_server_files(&data_dir, server.as_deref(), since, &job.dir) {
                    println!("could not keep the server's files: {e:#}");
                }
            }
            results.push(finished);
            if ksp.check_alive().is_err() {
                println!("KSP is gone; skipping the remaining scenarios");
                break;
            }
        }
    }

    if opts.attach {
        println!("leaving the attached KSP running (pid {}); `ksp-harness stop` to end it", ksp.pid);
    } else {
        let quit_started = Instant::now();
        let code = ksp.shutdown(driver_slot.as_mut(), Duration::from_secs(30));
        match code {
            Some(code) => println!(
                "[{:7.1}s] KSP exited with code {code} {:.1}s after quit",
                started.elapsed().as_secs_f64(),
                quit_started.elapsed().as_secs_f64()
            ),
            None => println!("[{:7.1}s] KSP did not exit cleanly on quit; killed", started.elapsed().as_secs_f64()),
        }
    }
    Ok(results)
}

fn run_one(ctx: &mut Ctx, scenario: &Scenario, allow_log_errors: bool) -> Result<()> {
    // Every scenario starts at the main menu. After a previous scenario (or
    // on an attached instance) that means going back there; a new game from
    // the menu is a clean reset.
    if ctx.driver.status()?["scene"] != "MAINMENU" {
        ctx.step("returning to main menu");
        ctx.call("scene", json!({"name": "MAINMENU"}))?;
    }
    ctx.wait(&["scene==MAINMENU", "transitioning==false"], 600)?;
    let baseline = ctx.call("log", json!({"since": 0, "limit": 0}))?["counts"].clone();
    ctx.step(format!("log counters at main menu: {baseline}"));

    match scenario.run {
        Run::Ksp(run) => run(ctx)?,
        Run::Flight(run) => crate::flight::in_ksp(ctx, run)?,
        Run::Mission(_) => bail!("{} is flown with no KSP: `just scenario {}`", scenario.name, scenario.name),
    }

    let log = ctx.call("log", json!({"since": baseline["seq"], "limit": 100}))?;
    let all = log["entries"].as_array().cloned().unwrap_or_default();
    let tolerated = std::mem::take(&mut ctx.tolerated);
    let (expected, entries): (Vec<Value>, Vec<Value>) =
        all.into_iter().partition(|e| tolerated.iter().any(|t| first_line(e["message"].as_str().unwrap_or("")).starts_with(t)));
    if !expected.is_empty() {
        ctx.metric("log_errors_expected_by_the_scenario", expected.len());
    }
    ctx.metric("log_errors_during_scenario", entries.len());
    if !entries.is_empty() {
        for e in &entries {
            println!("    [{}] {}", e["type"].as_str().unwrap_or("?"), first_line(e["message"].as_str().unwrap_or("")));
        }
        if !allow_log_errors {
            bail!("{} error(s)/exception(s) were logged during the scenario (--allow-log-errors to tolerate)", entries.len());
        }
    }
    Ok(())
}

/// The data directory of the server the mod is connected to, and its
/// executable as the install has it. None without Nova.Client.
fn server_files(ctx: &mut Ctx) -> Option<(PathBuf, PathBuf)> {
    let status = ctx.driver.call("nova", json!({"op": "status"})).ok()?;
    let log = PathBuf::from(status["server_log"].as_str()?);
    let pid = status["server_pid"].as_f64().unwrap_or(0.0) as u32;
    let running = std::fs::read_link(format!("/proc/{pid}/exe")).ok().filter(|_| pid != 0);
    let installed = ctx.ksp.ksp_dir.join("GameData/Nova/bin/nova-server");
    Some((log.parent()?.to_path_buf(), running.unwrap_or(installed)))
}

/// What a run leaves of its server's: its log, the journals written since
/// `since`, and, given one, the executable (only the one that recorded a
/// journal replays it).
pub fn keep_server_files(data_dir: &Path, server: Option<&Path>, since: std::time::SystemTime, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    let log = data_dir.join("nova-server.log");
    if log.is_file() {
        std::fs::copy(&log, to.join("nova-server.log"))?;
    }
    // A journal's records wait in its writer for a moment.
    std::thread::sleep(Duration::from_millis(1500));
    for entry in std::fs::read_dir(data_dir.join("journal")).into_iter().flatten().flatten() {
        if entry.metadata()?.modified()? >= since {
            std::fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    if let Some(server) = server {
        std::fs::copy(server, to.join("nova-server")).with_context(|| format!("copying {}", server.display()))?;
    }
    Ok(())
}

/// The end of a run: each scenario's metrics, then a line each with its
/// verdict. Whether every job ran and none failed.
pub fn summarise(jobs: &[Job], results: &[Finished]) -> bool {
    let title = |name: &str, repeat: usize| {
        if jobs.iter().any(|j| j.scenario.name == name && j.repeat > 1) { format!("{name} #{repeat}") } else { name.to_string() }
    };
    for r in results {
        println!("\n--- {} metrics", title(r.name, r.repeat));
        for (metric, value) in &r.metrics {
            println!("{metric:34} {value}");
        }
    }
    println!();
    for job in jobs {
        let title = title(job.scenario.name, job.repeat);
        match results.iter().find(|r| r.name == job.scenario.name && r.repeat == job.repeat) {
            Some(r) => {
                println!("=== scenario {title} {} ({} checks, {:.1}s) {}", r.verdict, r.checks, r.seconds, r.dir.display());
                for what in &r.failed {
                    println!("      did not hold: {what}");
                }
            }
            None => println!("=== scenario {title} NOT RUN"),
        }
    }
    results.len() == jobs.len() && results.iter().all(|r| r.verdict.ok())
}

/// Everything useful for diagnosing a failure, from the driver if it still
/// answers and from KSP.log regardless.
fn report_failure(e: &anyhow::Error, driver: Option<&mut Driver>, ksp: &Ksp) {
    if let Some(t) = e.downcast_ref::<WaitTimeout>() {
        println!("last status: {}", t.last);
    }
    if let Some(driver) = driver {
        if let Ok(status) = driver.status() {
            println!("status now: {status}");
        }
        if let Ok(dialogs) = driver.call("dialogs", json!({})) {
            println!("dialogs on screen: {dialogs}");
        }
        if let Ok(log) = driver.call("log", json!({"since": 0, "limit": 20})) {
            for entry in log["entries"].as_array().into_iter().flatten() {
                println!("  [{}] {}", entry["type"].as_str().unwrap_or("?"), first_line(entry["message"].as_str().unwrap_or("")));
            }
        }
    }
    let problems = ksp_log_problems(&ksp.ksp_log());
    println!("KSP.log has {} [ERR]/[EXC] line(s); last few:", problems.len());
    for (line, text) in problems.iter().rev().take(10).rev() {
        println!("  {line}: {text}");
    }
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A known failure excuses what was judged and nothing else: a run that
    /// broke off fails, and one that passes fails too, so that the mark goes.
    #[test]
    fn a_known_failure_excuses_only_what_was_judged() {
        for blocked_by in [None, Some(229)] {
            assert!(!verdict(Outcome::Broke, blocked_by).ok());
        }
        assert_eq!(verdict(Outcome::Judged, Some(229)), Verdict::FailedAsExpected(229));
        assert!(verdict(Outcome::Judged, Some(229)).ok());
        assert!(!verdict(Outcome::Judged, None).ok());
        assert!(verdict(Outcome::Held, None).ok());
        assert_eq!(verdict(Outcome::Held, Some(229)), Verdict::PassedUnexpectedly(229));
        assert!(!verdict(Outcome::Held, Some(229)).ok());
    }

    #[test]
    fn a_report_says_whether_it_was_judged_or_broke() {
        let mut r = Report::new(Instant::now(), PathBuf::new());
        r.check(true, "a").unwrap();
        assert_eq!(r.outcome(&Ok(())), Outcome::Held);
        r.judge(false, "b");
        assert_eq!(r.outcome(&Ok(())), Outcome::Judged);
        let broke = r.check(false, "c");
        assert_eq!(r.outcome(&broke), Outcome::Broke);
    }
}
