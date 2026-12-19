//! Scenario runner: boot KSP (or attach to a running one), run one or more
//! scripted checks in it, report, and always clean up.

use crate::driver::{Driver, WaitTimeout};
use crate::process::{ksp_log_problems, Ksp, LaunchOptions};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub struct Scenario {
    pub name: &'static str,
    pub about: &'static str,
    pub run: fn(&mut Ctx) -> Result<()>,
}

/// What a scenario gets to work with.
pub struct Ctx<'a> {
    pub driver: &'a mut Driver,
    pub ksp: &'a mut Ksp,
    started: Instant,
    metrics: Vec<(String, String)>,
    checks: usize,
    /// Log errors the running scenario expects, by the start of their first
    /// line (`tolerate_log_error`): counted as metrics, not failures.
    tolerated: Vec<&'static str>,
}

impl Ctx<'_> {
    /// Progress line, timestamped from harness start.
    pub fn step(&self, msg: impl AsRef<str>) {
        println!("[{:7.1}s] {}", self.started.elapsed().as_secs_f64(), msg.as_ref());
    }

    /// A log error this scenario causes and accepts, by the start of its
    /// first line: say why where it is called.
    pub fn tolerate_log_error(&mut self, starts_with: &'static str) {
        self.tolerated.push(starts_with);
    }

    /// Record a measurement for the end-of-run summary.
    pub fn metric(&mut self, name: &str, value: impl std::fmt::Display) {
        let value = value.to_string();
        self.step(format!("  metric {name} = {value}"));
        self.metrics.push((name.to_string(), value));
    }

    /// Assert; the message should state the invariant, not the outcome.
    pub fn check(&mut self, ok: bool, what: impl AsRef<str>) -> Result<()> {
        if !ok {
            bail!("check failed: {}", what.as_ref());
        }
        self.checks += 1;
        self.step(format!("  ok: {}", what.as_ref()));
        Ok(())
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
    /// Do not fail the run on errors/exceptions logged during the scenario.
    pub allow_log_errors: bool,
    /// Print the driver's phase-by-phase boot profile at the main menu.
    pub boot_profile: bool,
}

struct Outcome {
    name: &'static str,
    passed: bool,
    checks: usize,
    seconds: f64,
    metrics: Vec<(String, String)>,
}

/// Runs the scenarios in order in one KSP and returns Ok(true) if all
/// passed. KSP is booted once; between scenarios it is taken back to the
/// main menu, which is the reset every scenario starts from. Never leaves a
/// KSP it started running; with `attach` the pre-existing instance is left
/// alone.
pub fn run(scenarios: &[&Scenario], opts: &RunOptions) -> Result<bool> {
    let started = Instant::now();
    for scenario in scenarios {
        println!("=== scenario {}: {}", scenario.name, scenario.about);
    }
    let mut ksp = if opts.attach { Ksp::attach(&opts.launch.run_dir)? } else { Ksp::launch(&opts.launch)? };
    println!("[{:7.1}s] KSP pid {} port {}", started.elapsed().as_secs_f64(), ksp.pid, ksp.port);
    println!("           Player.log: {}", ksp.player_log().display());
    println!("           KSP.log:    {}", ksp.ksp_log().display());

    let mut results: Vec<Outcome> = Vec::new();
    let mut boot_metrics = Vec::new();
    let mut driver_slot: Option<Driver> = None;
    let boot = (|| -> Result<()> {
        let port = ksp.port;
        let driver = driver_slot.insert(Driver::connect_retry(port, Duration::from_secs(180), || ksp.check_alive())?);
        let mut ctx = Ctx { driver, ksp: &mut ksp, started, metrics: Vec::new(), checks: 0, tolerated: Vec::new() };
        let result = (|| -> Result<()> {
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
        boot_metrics = std::mem::take(&mut ctx.metrics);
        result
    })();
    if let Err(e) = &boot {
        println!("\n!!! KSP did not reach the main menu after {:.1}s", started.elapsed().as_secs_f64());
        println!("{e:#}");
        report_failure(e, driver_slot.as_mut(), &ksp);
    }

    if boot.is_ok() {
        for (index, scenario) in scenarios.iter().enumerate() {
            let scenario_started = Instant::now();
            let driver = driver_slot.as_mut().expect("driver connected when boot succeeded");
            let mut ctx = Ctx { driver, ksp: &mut ksp, started, metrics: Vec::new(), checks: 0, tolerated: Vec::new() };
            let outcome = (|| -> Result<()> {
                if scenarios.len() > 1 {
                    ctx.step(format!("--- scenario {} ({}/{})", scenario.name, index + 1, scenarios.len()));
                }
                // Every scenario starts at the main menu. After a previous
                // scenario (or on an attached instance) that means going
                // back there; a new game from the menu is a clean reset.
                if ctx.driver.status()?["scene"] != "MAINMENU" {
                    ctx.step("returning to main menu");
                    ctx.call("scene", json!({"name": "MAINMENU"}))?;
                }
                ctx.wait(&["scene==MAINMENU", "transitioning==false"], 600)?;
                let baseline = ctx.call("log", json!({"since": 0, "limit": 0}))?["counts"].clone();
                ctx.step(format!("log counters at main menu: {baseline}"));

                (scenario.run)(&mut ctx)?;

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
                    if !opts.allow_log_errors {
                        bail!("{} error(s)/exception(s) were logged during the scenario (--allow-log-errors to tolerate)", entries.len());
                    }
                }
                Ok(())
            })();
            let (metrics, checks) = (std::mem::take(&mut ctx.metrics), ctx.checks);
            let seconds = scenario_started.elapsed().as_secs_f64();
            if let Err(e) = &outcome {
                println!("\n!!! scenario {} FAILED after {:.1}s", scenario.name, started.elapsed().as_secs_f64());
                println!("{e:#}");
                report_failure(e, driver_slot.as_mut(), &ksp);
            }
            results.push(Outcome { name: scenario.name, passed: outcome.is_ok(), checks, seconds, metrics });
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

    if !boot_metrics.is_empty() {
        println!("\n--- boot metrics");
        for (name, value) in &boot_metrics {
            println!("{name:34} {value}");
        }
    }
    for result in &results {
        println!("\n--- {} metrics", result.name);
        for (metric, value) in &result.metrics {
            println!("{metric:34} {value}");
        }
    }
    println!();
    let total = started.elapsed().as_secs_f64();
    for scenario in scenarios {
        match results.iter().find(|r| r.name == scenario.name) {
            // The single-scenario line keeps its historical shape: the time
            // is the whole run, boot and shutdown included.
            Some(r) => println!(
                "=== scenario {} {} ({} checks, {:.1}s)",
                r.name,
                if r.passed { "PASSED" } else { "FAILED" },
                r.checks,
                if scenarios.len() == 1 { total } else { r.seconds }
            ),
            None => println!("=== scenario {} NOT RUN", scenario.name),
        }
    }
    if scenarios.len() > 1 {
        println!("=== {} scenarios in one KSP, {total:.1}s in all", scenarios.len());
    }
    Ok(boot.is_ok() && results.len() == scenarios.len() && results.iter().all(|r| r.passed))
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
