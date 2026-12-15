//! The topic channel (specs/topic-protocol.md), as little of it as
//! `nova-dbg` needs: handshake, subscribe, command, ping. Events are kept
//! raw, in arrival order; nothing is merged (the scripted client's
//! `TopicProbe` does that for tests, but depending on it would build the
//! whole server into this tool).

use std::net::TcpStream;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use nova_proto::topics as tp;
use prost::Message as _;
use tp::{client_message, server_event};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

pub struct TopicClient {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    pub welcome: tp::Welcome,
    next: u32,
    /// Events received and not yet taken, in order.
    pub events: Vec<tp::ServerEvent>,
}

impl TopicClient {
    pub fn connect(url: &str, token: &str) -> Result<TopicClient> {
        let (ws, _) = tungstenite::connect(url).map_err(|e| anyhow!("WebSocket handshake with {url} failed: {e}"))?;
        if let MaybeTlsStream::Plain(s) = ws.get_ref() {
            s.set_read_timeout(Some(Duration::from_secs(10)))?;
            s.set_nodelay(true)?;
        }
        let mut c = TopicClient { ws, welcome: tp::Welcome::default(), next: 1, events: Vec::new() };
        c.send(client_message::Kind::Hello(tp::Hello {
            protocol: tp::PROTOCOL,
            client: format!("nova-dbg {}", env!("CARGO_PKG_VERSION")),
            token: token.into(),
        }))?;
        let first = c.read()?.ok_or_else(|| anyhow!("the topic channel closed before Welcome"))?;
        match first.events.into_iter().next().and_then(|e| e.kind) {
            Some(server_event::Kind::Welcome(w)) => {
                c.welcome = w;
                Ok(c)
            }
            Some(server_event::Kind::Reject(r)) => bail!("nova-server refused the topic connection: {}", r.message),
            other => bail!("expected Welcome or Reject, got {other:?}"),
        }
    }

    fn id(&mut self) -> u32 {
        let id = self.next;
        self.next += 1;
        id
    }

    fn send(&mut self, kind: client_message::Kind) -> Result<()> {
        let msg = tp::ClientMessage { kind: Some(kind) };
        self.ws.send(Message::Binary(msg.encode_to_vec().into())).context("writing to the topic channel")
    }

    fn read(&mut self) -> Result<Option<tp::ServerMessage>> {
        loop {
            match self.ws.read() {
                Ok(Message::Binary(b)) => return tp::ServerMessage::decode(b.as_ref()).map(Some).context("an undecodable ServerMessage"),
                Ok(Message::Close(_)) => return Ok(None),
                Ok(_) => {}
                Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => return Ok(None),
                Err(e) => return Err(e).context("reading the topic channel"),
            }
        }
    }

    /// Read until `done` finds what it wants among the events read by this
    /// call; all of them are also kept in `events`.
    fn until<T>(&mut self, mut done: impl FnMut(&tp::ServerEvent) -> Option<T>) -> Result<T> {
        loop {
            let msg = self.read()?.ok_or_else(|| anyhow!("the topic channel closed"))?;
            let mut found = None;
            for e in msg.events {
                if found.is_none() {
                    found = done(&e);
                }
                self.events.push(e);
            }
            if let Some(f) = found {
                return Ok(f);
            }
        }
    }

    /// Subscribe; returns the subscription's id once the server has answered
    /// it (a Ping round trip: inputs are handled in order).
    pub fn subscribe(&mut self, kind: tp::TopicKind, id: u32) -> Result<u32> {
        let sub = self.id();
        self.send(client_message::Kind::Subscribe(tp::Subscribe { sub, topic: Some(tp::TopicRef { kind: kind as i32, id }) }))?;
        self.sync()?;
        Ok(sub)
    }

    /// A Ping round trip: everything the server sent before it is in `events`.
    pub fn sync(&mut self) -> Result<()> {
        let nonce = self.id();
        self.send(client_message::Kind::Ping(tp::Ping { nonce }))?;
        self.until(|e| matches!(&e.kind, Some(server_event::Kind::Pong(p)) if p.nonce == nonce).then_some(()))
    }

    pub fn command(&mut self, op: tp::command::Op) -> Result<tp::CommandResult> {
        let id = self.id();
        self.send(client_message::Kind::Command(tp::Command { id, op: Some(op) }))?;
        self.until(|e| match &e.kind {
            Some(server_event::Kind::Result(r)) if r.id == id => Some(r.clone()),
            _ => None,
        })
    }
}
