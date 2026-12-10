//! Scenario runner: boot KSP (or attach to a running one), run a scripted
//! check, report, and always clean up.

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
}

impl Ctx<'_> {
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
}

/// Runs the scenario and returns Ok(true) on pass. Never leaves a KSP it
/// started running; with `attach` the pre-existing instance is left alone.
pub fn run(scenario: &Scenario, opts: &RunOptions) -> Result<bool> {
    let started = Instant::now();
    println!("=== scenario {}: {}", scenario.name, scenario.about);
    let mut ksp = if opts.attach { Ksp::attach(&opts.launch.run_dir)? } else { Ksp::launch(&opts.launch)? };
    println!("[{:7.1}s] KSP pid {} port {}", started.elapsed().as_secs_f64(), ksp.pid, ksp.port);
    println!("           Player.log: {}", ksp.player_log().display());
    println!("           KSP.log:    {}", ksp.ksp_log().display());

    let mut metrics = Vec::new();
    let mut checks = 0;
    let mut driver_slot: Option<Driver> = None;
    let outcome = (|| -> Result<()> {
        let port = ksp.port;
        let driver = driver_slot.insert(Driver::connect_retry(port, Duration::from_secs(180), || ksp.check_alive())?);
        let mut ctx = Ctx { driver, ksp: &mut ksp, started, metrics: Vec::new(), checks: 0 };
        let result = (|| -> Result<()> {
            if opts.attach {
                let status = ctx.driver.status()?;
                if status["scene"] != "MAINMENU" {
                    ctx.step("attached; returning to main menu");
                    ctx.call("scene", json!({"name": "MAINMENU"}))?;
                }
            } else {
                ctx.metric("driver_up_s", format!("{:.1}", started.elapsed().as_secs_f64()));
            }
            ctx.wait(&["scene==MAINMENU", "transitioning==false"], 600)?;
            if !opts.attach {
                ctx.metric("boot_to_mainmenu_s", format!("{:.1}", started.elapsed().as_secs_f64()));
                ctx.memory_metric("mainmenu");
            }
            let baseline = ctx.call("log", json!({"since": 0, "limit": 0}))?["counts"].clone();
            ctx.step(format!("log counters at main menu: {baseline}"));

            (scenario.run)(&mut ctx)?;

            let log = ctx.call("log", json!({"since": baseline["seq"], "limit": 100}))?;
            let entries = log["entries"].as_array().cloned().unwrap_or_default();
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
        metrics = std::mem::take(&mut ctx.metrics);
        checks = ctx.checks;
        result
    })();

    let passed = outcome.is_ok();
    if let Err(e) = &outcome {
        println!("\n!!! scenario {} FAILED after {:.1}s", scenario.name, started.elapsed().as_secs_f64());
        println!("{e:#}");
        if let Some(t) = e.downcast_ref::<WaitTimeout>() {
            println!("last status: {}", t.last);
        }
        if let Some(driver) = driver_slot.as_mut() {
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

    println!("\n--- {} metrics", scenario.name);
    for (name, value) in &metrics {
        println!("{name:34} {value}");
    }
    println!(
        "=== scenario {} {} ({} checks, {:.1}s)",
        scenario.name,
        if passed { "PASSED" } else { "FAILED" },
        checks,
        started.elapsed().as_secs_f64()
    );
    Ok(passed)
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("")
}
