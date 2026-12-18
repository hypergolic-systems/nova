//! A blocking client for the debug channel (proto/nova_debug.proto): what
//! `nova-dbg` speaks, for tests.

use std::collections::BTreeMap;
use std::io::Write;
use std::net::TcpStream;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use nova_proto::control as cp;
use nova_proto::debug as dp;
use nova_proto::framing;
use dp::{debug_request, debug_response};

pub struct DebugPeer {
    stream: TcpStream,
    next: u32,
    /// Responses read while waiting for another.
    early: BTreeMap<u32, dp::DebugResponse>,
    pub welcome: dp::Welcome,
}

impl DebugPeer {
    /// Open the socket without saying Hello.
    pub fn open(addr: &str) -> Result<TcpStream> {
        let stream = TcpStream::connect(addr).with_context(|| format!("connecting to {addr}"))?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        Ok(stream)
    }

    /// Connect and say Hello; an error if the server rejects it.
    pub fn connect(addr: &str, token: &str) -> Result<Self> {
        match Self::hello(addr, dp::PROTOCOL, token)? {
            Ok(peer) => Ok(peer),
            Err(reject) => bail!("nova-server rejected the debug connection: {}", reject.message),
        }
    }

    /// Connect and say Hello with this protocol and token: the peer, or the
    /// server's Reject.
    pub fn hello(addr: &str, protocol: u32, token: &str) -> Result<std::result::Result<Self, dp::Reject>> {
        let mut stream = Self::open(addr)?;
        let hello = dp::DebugRequest {
            id: 1,
            kind: Some(debug_request::Kind::Hello(dp::Hello { protocol, token: token.to_string(), client: "nova-scripted-client".into() })),
        };
        framing::write(&mut stream, &hello).context("sending Hello")?;
        let answer: dp::DebugResponse = framing::read(&mut stream)?.ok_or_else(|| anyhow!("the server closed the debug connection"))?;
        match answer.kind {
            Some(debug_response::Kind::Welcome(welcome)) => Ok(Ok(DebugPeer { stream, next: 2, early: BTreeMap::new(), welcome })),
            Some(debug_response::Kind::Reject(r)) => Ok(Err(r)),
            other => bail!("expected Welcome or Reject, got {other:?}"),
        }
    }

    /// Send a request; returns its id.
    pub fn send(&mut self, kind: debug_request::Kind) -> Result<u32> {
        let id = self.next;
        self.next += 1;
        framing::write(&mut self.stream, &dp::DebugRequest { id, kind: Some(kind) }).context("sending to nova-server")?;
        Ok(id)
    }

    /// Bytes that are not a protocol message, for robustness tests.
    pub fn send_raw(&mut self, bytes: &[u8]) -> Result<()> {
        self.stream.write_all(bytes).context("sending to nova-server")
    }

    /// The response to request `id`, keeping any other that arrives first.
    pub fn wait(&mut self, id: u32) -> Result<debug_response::Kind> {
        loop {
            if let Some(r) = self.early.remove(&id) {
                return r.kind.ok_or_else(|| anyhow!("an empty response"));
            }
            let r: dp::DebugResponse = framing::read(&mut self.stream)
                .context("reading from nova-server")?
                .ok_or_else(|| anyhow!("the server closed the debug connection"))?;
            self.early.insert(r.id, r);
        }
    }

    /// Send a request and wait for its response.
    pub fn request(&mut self, kind: debug_request::Kind) -> Result<debug_response::Kind> {
        let id = self.send(kind)?;
        self.wait(id)
    }

    /// `Ok(None)` once the server has closed the connection.
    pub fn read_or_eof(&mut self) -> Result<Option<dp::DebugResponse>> {
        match framing::read(&mut self.stream) {
            Ok(m) => Ok(m),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset) => Ok(None),
            Err(e) => Err(e).context("reading from nova-server"),
        }
    }

    pub fn status(&mut self) -> Result<dp::StatusReply> {
        match self.request(debug_request::Kind::Status(dp::Status {}))? {
            debug_response::Kind::Status(s) => Ok(s),
            other => bail!("expected a status, got {other:?}"),
        }
    }

    /// The aerodynamic model the server holds for `vessel`, read by the
    /// server's own decoder (`aero::model_from_proto`); the server's error,
    /// or a model the decoder refuses, as `Err`.
    pub fn aero_model(&mut self, vessel: u32) -> Result<std::result::Result<nova_aero::model::Model, String>> {
        match self.request(debug_request::Kind::AeroModelOf(dp::AeroModelOf { vessel }))? {
            debug_response::Kind::AeroModel(m) => Ok(nova_server::aero::model_from_proto(&m).ok_or_else(|| format!("model {} of vessel {vessel} cannot be read", m.serial))),
            debug_response::Kind::Error(e) => Ok(Err(e)),
            other => bail!("expected a model, got {other:?}"),
        }
    }

    /// Inspect's text, or the server's error as `Err`.
    pub fn inspect(&mut self, root: &str, id: u32) -> Result<std::result::Result<String, String>> {
        match self.request(debug_request::Kind::Inspect(dp::Inspect { root: root.into(), id }))? {
            debug_response::Kind::Text(t) => Ok(Ok(t)),
            debug_response::Kind::Error(e) => Ok(Err(e)),
            other => bail!("expected text, got {other:?}"),
        }
    }

    /// A control-channel command; its result, or the server's refusal as
    /// `Err` of the message.
    pub fn control(&mut self, op: cp::command::Op) -> Result<std::result::Result<cp::CommandResult, String>> {
        match self.request(debug_request::Kind::Control(cp::Command { id: 0, op: Some(op) }))? {
            debug_response::Kind::Control(r) => Ok(Ok(r)),
            debug_response::Kind::Error(e) => Ok(Err(e)),
            other => bail!("expected a command result, got {other:?}"),
        }
    }

    /// A clock request (Advance, Run, Stop): where the clock is, or why not.
    pub fn clock(&mut self, kind: debug_request::Kind) -> Result<std::result::Result<dp::ClockReply, String>> {
        match self.request(kind)? {
            debug_response::Kind::Clock(c) => Ok(Ok(c)),
            debug_response::Kind::Error(e) => Ok(Err(e)),
            other => bail!("expected the clock, got {other:?}"),
        }
    }

    pub fn advance(&mut self, seconds: f64) -> Result<std::result::Result<dp::ClockReply, String>> {
        self.clock(debug_request::Kind::Advance(dp::Advance { seconds }))
    }

    pub fn run(&mut self, rate: f64) -> Result<std::result::Result<dp::ClockReply, String>> {
        self.clock(debug_request::Kind::Run(dp::Run { rate }))
    }

    pub fn stop(&mut self) -> Result<std::result::Result<dp::ClockReply, String>> {
        self.clock(debug_request::Kind::Stop(dp::Stop {}))
    }

    /// Evaluate in the attached KSP: the JSON, or the error.
    pub fn eval(&mut self, code: &str, timeout_ms: u32) -> Result<std::result::Result<String, String>> {
        let eval = dp::Eval { code: code.into(), timeout_ms, ..Default::default() };
        match self.request(debug_request::Kind::Eval(eval))? {
            debug_response::Kind::Json(j) => Ok(Ok(j)),
            debug_response::Kind::Error(e) => Ok(Err(e)),
            other => bail!("expected JSON, got {other:?}"),
        }
    }

    /// A screenshot of the attached KSP: the PNG, or the error.
    pub fn screenshot(&mut self, timeout_ms: u32) -> Result<std::result::Result<Vec<u8>, String>> {
        match self.request(debug_request::Kind::Screenshot(dp::Screenshot { max_width: 0, timeout_ms }))? {
            debug_response::Kind::Png(p) => Ok(Ok(p)),
            debug_response::Kind::Error(e) => Ok(Err(e)),
            other => bail!("expected a PNG, got {other:?}"),
        }
    }
}
