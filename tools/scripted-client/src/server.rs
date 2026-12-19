//! Starting a `nova-server` process the way the mod will: as a child, with a
//! pipe on its standard input, reading its one-line announcement.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};

/// What the server said about itself on standard output.
#[derive(Clone, Debug)]
pub struct Announcement {
    pub control: String,
    pub topics: String,
    pub token: String,
    pub log: PathBuf,
    pub pid: u32,
    pub instance: String,
    /// The debug channel's address, if development commands are on.
    pub debug: Option<String>,
}

impl Announcement {
    pub fn parse(line: &str) -> Result<Self> {
        let v: serde_json::Value = serde_json::from_str(line).context("the announcement is not JSON")?;
        let s = &v["nova_server"];
        let text = |key: &str| -> Result<String> {
            s[key].as_str().map(str::to_string).ok_or_else(|| anyhow!("announcement has no {key:?}: {line}"))
        };
        Ok(Announcement {
            control: text("control")?,
            topics: text("topics")?,
            token: text("token")?,
            log: PathBuf::from(text("log")?),
            pid: s["pid"].as_u64().unwrap_or(0) as u32,
            instance: text("instance")?,
            debug: s["debug"].as_str().map(str::to_string),
        })
    }
}

pub struct ServerProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    pub announcement: Announcement,
}

impl ServerProcess {
    /// Start `bin` with `args` and wait for its announcement.
    pub fn spawn(bin: &Path, args: &[&str]) -> Result<Self> {
        Self::spawn_without(bin, args, &[])
    }

    /// [`ServerProcess::spawn`], with the variables `unset` taken out of
    /// the environment it inherits.
    pub fn spawn_without(bin: &Path, args: &[&str], unset: &[&str]) -> Result<Self> {
        let mut command = Command::new(bin);
        for v in unset {
            command.env_remove(v);
        }
        let mut child = command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| format!("starting {}", bin.display()))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line).context("reading the announcement")?;
        if line.trim().is_empty() {
            let _ = child.kill();
            let status = child.wait()?;
            bail!("nova-server exited ({status}) without announcing itself");
        }
        let announcement = Announcement::parse(line.trim())?;
        Ok(ServerProcess { child, stdin, announcement })
    }

    /// Close the server's standard input, as a dying parent would.
    pub fn close_stdin(&mut self) {
        self.stdin = None;
    }

    /// Wait for the process to exit by itself.
    pub fn wait_exit(&mut self, timeout: Duration) -> Result<ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(status);
            }
            if Instant::now() > deadline {
                bail!("nova-server (pid {}) did not exit within {timeout:?}", self.child.id());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Send SIGTERM (Unix).
    #[cfg(unix)]
    pub fn terminate(&mut self) {
        let _ = Command::new("kill").arg("-TERM").arg(self.child.id().to_string()).status();
    }

    pub fn log_text(&self) -> String {
        std::fs::read_to_string(&self.announcement.log).unwrap_or_default()
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        if self.is_running() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
