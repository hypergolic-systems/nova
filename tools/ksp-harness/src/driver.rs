//! Client for the in-game `Nova.TestDriver` addon.
//!
//! One request per line, one response per line:
//! `{"id":1,"cmd":"status","args":{}}` -> `{"id":1,"ok":true,"result":{..}}`.
//! Commands execute on KSP's main thread and return immediately; anything
//! that takes time (scene loads, physics) is waited for here by polling
//! `status`.

use crate::cond::Cond;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

pub struct Driver {
    reader: BufReader<TcpStream>,
    next_id: u64,
    /// How often waits poll `status`.
    pub poll_interval: Duration,
}

/// A wait that ran out of time, with the last status seen.
#[derive(Debug)]
pub struct WaitTimeout {
    pub what: String,
    pub timeout: Duration,
    pub last: Value,
}

impl std::fmt::Display for WaitTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "timed out after {:.0?} waiting for {}", self.timeout, self.what)
    }
}

impl std::error::Error for WaitTimeout {}

impl Driver {
    /// Connect once. Fails immediately if nothing is listening.
    pub fn connect(port: u16) -> Result<Driver> {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
            .with_context(|| format!("no test driver listening on {addr}"))?;
        stream.set_nodelay(true)?;
        // A scene load blocks KSP's main thread for many seconds, so a
        // reply can legitimately take a long time.
        stream.set_read_timeout(Some(Duration::from_secs(180)))?;
        Ok(Driver { reader: BufReader::new(stream), next_id: 1, poll_interval: Duration::from_millis(250) })
    }

    /// Keep trying to connect until the driver is up. `alive` is polled
    /// between attempts so a dead KSP fails fast instead of timing out.
    pub fn connect_retry(port: u16, timeout: Duration, mut alive: impl FnMut() -> Result<()>) -> Result<Driver> {
        let start = Instant::now();
        loop {
            alive()?;
            match Driver::connect(port) {
                Ok(mut driver) => {
                    if driver.call("status", json!({})).is_ok() {
                        return Ok(driver);
                    }
                }
                Err(e) if start.elapsed() > timeout => {
                    return Err(e.context(format!("test driver did not come up within {timeout:.0?}")));
                }
                Err(_) => {}
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    /// Send one command and return its `result`, or the driver's error.
    pub fn call(&mut self, cmd: &str, args: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let mut line = serde_json::to_string(&json!({"id": id, "cmd": cmd, "args": args}))?;
        line.push('\n');
        self.reader.get_mut().write_all(line.as_bytes()).context("sending command to KSP")?;
        let mut reply = String::new();
        let n = self.reader.read_line(&mut reply).with_context(|| format!("waiting for reply to '{cmd}'"))?;
        if n == 0 {
            bail!("KSP closed the connection while handling '{cmd}'");
        }
        let reply: Value = serde_json::from_str(&reply).with_context(|| format!("malformed reply to '{cmd}': {reply}"))?;
        if reply["id"].as_u64() != Some(id) {
            bail!("reply id mismatch for '{cmd}': {reply}");
        }
        if reply["ok"].as_bool() == Some(true) {
            return Ok(reply["result"].clone());
        }
        let error = reply["error"].as_str().unwrap_or("unknown error");
        match reply["stack"].as_str() {
            Some(stack) => Err(anyhow!("command '{cmd}' failed: {error}\n{stack}")),
            None => Err(anyhow!("command '{cmd}' failed: {error}")),
        }
    }

    pub fn status(&mut self) -> Result<Value> {
        self.call("status", json!({}))
    }

    /// Poll `status` until `done` returns true; returns that status.
    pub fn wait_until(&mut self, what: &str, timeout: Duration, mut done: impl FnMut(&Value) -> bool) -> Result<Value> {
        let start = Instant::now();
        loop {
            let status = self.status()?;
            if done(&status) {
                return Ok(status);
            }
            if start.elapsed() >= timeout {
                return Err(WaitTimeout { what: what.to_string(), timeout, last: status }.into());
            }
            std::thread::sleep(self.poll_interval);
        }
    }

    /// Poll `status` until every condition holds.
    pub fn wait_for(&mut self, conds: &[Cond], timeout: Duration) -> Result<Value> {
        let what = conds.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(" && ");
        self.wait_until(&what, timeout, |s| conds.iter().all(|c| c.holds(s))).map_err(|e| {
            match e.downcast_ref::<WaitTimeout>() {
                Some(t) => {
                    let actual = conds.iter().map(|c| c.describe_actual(&t.last)).collect::<Vec<_>>().join(", ");
                    anyhow!("{t} (last seen: {actual})")
                }
                None => e,
            }
        })
    }

    /// `wait_for` with conditions given as strings; panics on a malformed
    /// condition since those are literals in scenario code.
    pub fn wait(&mut self, conds: &[&str], timeout_secs: u64) -> Result<Value> {
        let conds: Vec<Cond> = conds.iter().map(|c| c.parse().expect("malformed condition literal")).collect();
        self.wait_for(&conds, Duration::from_secs(timeout_secs))
    }
}
