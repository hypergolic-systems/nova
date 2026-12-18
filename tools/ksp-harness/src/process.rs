//! Launching and reaping a headless KSP.
//!
//! KSP is started as `./KSP.x86_64 -batchmode -nographics` from its install
//! directory (Unity's null graphics device; no display needed). Instances
//! are isolated per install directory: one install runs at most one KSP
//! (a second would fight over KSP.log, settings.cfg and the saves), but
//! several installs can run side by side, each with its own run directory
//! and driver port. KSP processes of other installs are never touched.

use crate::driver::Driver;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const KSP_BINARY: &str = "KSP.x86_64";
pub const PORT_ENV: &str = "NOVA_TESTDRIVER_PORT";
/// Launch instant (Unix seconds), so the driver's boot profile can account
/// for the time before the first addon runs.
pub const LAUNCHED_ENV: &str = "NOVA_TESTDRIVER_LAUNCHED_UNIX";
/// Comma-separated test-only start-up shortcuts; see plugins/Nova.TestDriver/FastBoot.cs.
pub const FASTBOOT_ENV: &str = "NOVA_TESTDRIVER_FASTBOOT";
/// Dragonglass's telemetry port (its `TelemetryAddon`). Every KSP the
/// harness starts gets 0, a free port of its own, so that KSPs side by side
/// do not fight over Dragonglass's default (8787) and log a failed bind;
/// `--ksp-env DRAGONGLASS_TELEMETRY_PORT=<n>` overrides it.
pub const DRAGONGLASS_PORT_ENV: &str = "DRAGONGLASS_TELEMETRY_PORT";
/// Where `just test-driver-install` puts the addon, relative to the KSP dir.
pub const DRIVER_DLL: &str = "GameData/NovaTestDriver/Nova.TestDriver.dll";

#[derive(Debug, Clone)]
pub struct LaunchOptions {
    pub ksp_dir: PathBuf,
    /// Receives Player.log, KSP's stdout and instance.json.
    pub run_dir: PathBuf,
    /// Driver port; 0 picks a free one.
    pub port: u16,
    /// Extra environment for KSP (fast-boot switches read by the driver).
    pub env: Vec<(String, String)>,
    /// Extra command-line arguments for KSP.
    pub args: Vec<String>,
    /// Detached instances outlive the harness process (`ksp-harness start`).
    /// Attached ones are killed when the harness exits, however it exits.
    pub detach: bool,
}

pub struct Ksp {
    pub pid: u32,
    pub port: u16,
    pub ksp_dir: PathBuf,
    pub run_dir: PathBuf,
    child: Option<Child>,
    kill_on_drop: bool,
}

/// PIDs of the KSP players running out of `ksp_dir` (a canonical path).
/// Other installs' processes are not ours to see or stop.
pub fn running_ksp_pids(ksp_dir: &Path) -> Vec<u32> {
    all_ksp_pids()
        .into_iter()
        .filter(|pid| {
            let link = |name: &str| fs::read_link(format!("/proc/{pid}/{name}")).ok();
            link("cwd").as_deref() == Some(ksp_dir) || link("exe").as_deref() == Some(&ksp_dir.join(KSP_BINARY))
        })
        .collect()
}

/// A free TCP port on 127.0.0.1 (racy by nature, but the window is small
/// and a clash fails loudly: the driver logs that it could not listen).
pub fn free_port() -> Result<u16> {
    Ok(std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// PIDs of every running KSP player on this machine.
pub fn all_ksp_pids() -> Vec<u32> {
    let mut pids = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else { return pids };
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        if let Ok(comm) = fs::read_to_string(entry.path().join("comm")) {
            if comm.trim() == KSP_BINARY && !is_zombie(pid) {
                pids.push(pid);
            }
        }
    }
    pids
}

fn is_zombie(pid: u32) -> bool {
    // Field 3 of /proc/<pid>/stat, after the parenthesised command name.
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|s| s.rsplit_once(") ").map(|(_, rest)| rest.starts_with('Z')))
        .unwrap_or(true)
}

fn pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists() && !is_zombie(pid)
}

impl Ksp {
    pub fn player_log(&self) -> PathBuf {
        self.run_dir.join("Player.log")
    }

    pub fn ksp_log(&self) -> PathBuf {
        self.ksp_dir.join("KSP.log")
    }

    fn instance_file(run_dir: &Path) -> PathBuf {
        run_dir.join("instance.json")
    }

    pub fn launch(opts: &LaunchOptions) -> Result<Ksp> {
        // Canonical, so KSP's own idea of its root path (and every path it
        // logs) has no `..` or symlink in it.
        let ksp_dir = opts
            .ksp_dir
            .canonicalize()
            .with_context(|| format!("KSP directory {} not found (set --ksp-dir)", opts.ksp_dir.display()))?;
        let binary = ksp_dir.join(KSP_BINARY);
        if !binary.is_file() {
            bail!("no {KSP_BINARY} in {} (set --ksp-dir)", ksp_dir.display());
        }
        if !ksp_dir.join(DRIVER_DLL).is_file() {
            bail!(
                "test driver is not installed: {} is missing. Run `just test-driver-install`.",
                ksp_dir.join(DRIVER_DLL).display()
            );
        }
        let running = running_ksp_pids(&ksp_dir);
        if !running.is_empty() {
            bail!(
                "KSP is already running from {} (pid {running:?}); one instance per install. Use `ksp-harness stop`, or another install (see `ksp-harness clone`).",
                ksp_dir.display()
            );
        }
        fs::create_dir_all(&opts.run_dir)?;
        let run_dir = opts.run_dir.canonicalize()?;
        if let Ok(other) = Self::attach(&run_dir) {
            bail!(
                "run directory {} belongs to a running instance (pid {}, install {}); give each instance its own --run-dir",
                run_dir.display(),
                other.pid,
                other.ksp_dir.display()
            );
        }
        let port = if opts.port == 0 { free_port()? } else { opts.port };
        let player_log = run_dir.join("Player.log");
        let _ = fs::remove_file(&player_log);
        let stdout = fs::File::create(run_dir.join("ksp.stdout.log"))?;
        let stderr = stdout.try_clone()?;

        let mut command = Command::new(&binary);
        command
            .current_dir(&ksp_dir)
            .args(["-batchmode", "-nographics", "-logFile"])
            .arg(&player_log)
            .args(&opts.args)
            .env(PORT_ENV, port.to_string())
            .env(LAUNCHED_ENV, format!("{:.3}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs_f64()))
            .env(DRAGONGLASS_PORT_ENV, "0")
            // After the defaults: `--ksp-env` overrides them.
            .envs(opts.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr);
        let detach = opts.detach;
        // SAFETY: only async-signal-safe libc calls between fork and exec.
        unsafe {
            command.pre_exec(move || {
                // Own session and process group: terminal signals aimed at
                // the harness do not reach KSP, and we can kill the group.
                libc::setsid();
                if !detach {
                    // If the harness dies for any reason (including SIGKILL
                    // from a test timeout), the kernel kills KSP too.
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                }
                Ok(())
            });
        }
        let child = command.spawn().with_context(|| format!("starting {}", binary.display()))?;
        let ksp = Ksp {
            pid: child.id(),
            port,
            ksp_dir,
            run_dir: run_dir.clone(),
            child: Some(child),
            kill_on_drop: !opts.detach,
        };
        let instance = json!({
            "pid": ksp.pid,
            "port": ksp.port,
            "ksp_dir": ksp.ksp_dir,
            "player_log": ksp.player_log(),
            "ksp_log": ksp.ksp_log(),
            "detached": opts.detach,
        });
        fs::write(Self::instance_file(&run_dir), serde_json::to_string_pretty(&instance)?)?;
        Ok(ksp)
    }

    /// Reattach to the instance recorded in `run_dir` by a previous launch.
    pub fn attach(run_dir: &Path) -> Result<Ksp> {
        let file = Self::instance_file(run_dir);
        let text = fs::read_to_string(&file)
            .with_context(|| format!("no running instance recorded ({} missing); use `ksp-harness start`", file.display()))?;
        let v: Value = serde_json::from_str(&text)?;
        let pid = v["pid"].as_u64().ok_or_else(|| anyhow!("bad instance file"))? as u32;
        if !all_ksp_pids().contains(&pid) {
            let _ = fs::remove_file(&file);
            bail!("recorded KSP instance (pid {pid}) is no longer running");
        }
        Ok(Ksp {
            pid,
            port: v["port"].as_u64().ok_or_else(|| anyhow!("bad instance file"))? as u16,
            ksp_dir: PathBuf::from(v["ksp_dir"].as_str().unwrap_or_default()),
            run_dir: run_dir.to_path_buf(),
            child: None,
            kill_on_drop: false,
        })
    }

    /// Error if KSP has exited, with the tail of its log.
    pub fn check_alive(&mut self) -> Result<()> {
        let dead = match &mut self.child {
            Some(child) => child.try_wait()?.map(|s| s.to_string()),
            None => (!pid_alive(self.pid)).then(|| "exited".to_string()),
        };
        match dead {
            None => Ok(()),
            Some(status) => bail!(
                "KSP exited unexpectedly ({status}). Tail of {}:\n{}",
                self.player_log().display(),
                tail(&self.player_log(), 30)
            ),
        }
    }

    /// (resident, peak resident) memory in MiB.
    pub fn memory_mb(&self) -> Option<(f64, f64)> {
        let status = fs::read_to_string(format!("/proc/{}/status", self.pid)).ok()?;
        let field = |name: &str| -> Option<f64> {
            let line = status.lines().find(|l| l.starts_with(name))?;
            let kb: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
            Some(kb / 1024.0)
        };
        Some((field("VmRSS:")?, field("VmHWM:")?))
    }

    /// Ask KSP to quit through the driver, wait for it, then make sure:
    /// whatever happens, no KSP process is left behind. Returns the exit
    /// code if KSP exited by itself.
    pub fn shutdown(&mut self, driver: Option<&mut Driver>, grace: Duration) -> Option<i32> {
        if let Some(driver) = driver {
            let _ = driver.call("quit", json!({"code": 0}));
        }
        let start = Instant::now();
        let mut code = None;
        loop {
            match &mut self.child {
                Some(child) => {
                    if let Ok(Some(status)) = child.try_wait() {
                        code = status.code();
                        break;
                    }
                }
                None => {
                    if !pid_alive(self.pid) {
                        break;
                    }
                }
            }
            if start.elapsed() > grace {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        self.kill();
        code
    }

    /// SIGKILL the whole process group and reap.
    pub fn kill(&mut self) {
        // SAFETY: plain kill(2) calls. The pid is our own session leader
        // (setsid in pre_exec), so the negative pid addresses its group.
        unsafe {
            libc::kill(-(self.pid as i32), libc::SIGKILL);
            libc::kill(self.pid as i32, libc::SIGKILL);
        }
        if let Some(child) = &mut self.child {
            let _ = child.wait();
        } else {
            let start = Instant::now();
            while pid_alive(self.pid) && start.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let _ = fs::remove_file(Self::instance_file(&self.run_dir));
        self.kill_on_drop = false;
    }
}

impl Drop for Ksp {
    fn drop(&mut self) {
        if self.kill_on_drop {
            self.kill();
        }
    }
}

/// Last `n` lines of a file, or a note that it could not be read.
pub fn tail(path: &Path, n: usize) -> String {
    match fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.lines().collect();
            lines[lines.len().saturating_sub(n)..].join("\n")
        }
        Err(e) => format!("<cannot read {}: {e}>", path.display()),
    }
}

/// Error and exception lines from KSP.log (`[ERR ..]`, `[EXC ..]`), as
/// (line number, text). Independent of the driver, so it also works when
/// KSP died before the driver came up.
pub fn ksp_log_problems(ksp_log: &Path) -> Vec<(usize, String)> {
    let Ok(bytes) = fs::read(ksp_log) else { return Vec::new() };
    String::from_utf8_lossy(&bytes)
        .lines()
        .enumerate()
        .filter(|(_, l)| l.starts_with("[ERR ") || l.starts_with("[EXC "))
        .map(|(i, l)| (i + 1, l.to_string()))
        .collect()
}
