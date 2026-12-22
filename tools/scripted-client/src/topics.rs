//! A minimal blocking client for the topic channel
//! (specs/topic-protocol.md), so a test can watch what the UI would see.
//!
//! It applies messages by the same rules as the TypeScript client: a
//! `ServerMessage` is atomic, a full frame replaces, a delta merges by key,
//! and a Clock frame with a new epoch voids everything else first.

use std::collections::BTreeMap;
use std::net::TcpStream;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use nova_proto::topics as tp;
use prost::Message as _;
use tp::{client_message, server_event, topic_data, TopicKind};
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// One topic as the probe knows it.
#[derive(Clone, Debug, PartialEq)]
pub enum TopicState {
    /// Subscribed, no answer yet; or voided by a timeline reset.
    Pending,
    Absent { reason: i32, successor: u32 },
    Live,
}

pub struct TopicProbe {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    pub welcome: tp::Welcome,
    next_sub: u32,
    next_nonce: u32,
    next_command: u32,
    subs: BTreeMap<u32, (TopicKind, u32)>,
    pub states: BTreeMap<(TopicKind, u32), TopicState>,

    pub clock: Option<tp::Clock>,
    pub session: Option<tp::Session>,
    pub vessels: BTreeMap<u32, tp::VesselSummary>,
    pub structures: BTreeMap<u32, tp::VesselStructure>,
    /// Vessel id to part id to tanks.
    pub tanks: BTreeMap<u32, BTreeMap<u32, tp::PartTanks>>,
    /// Vessel id to part id to electrical state.
    pub power: BTreeMap<u32, BTreeMap<u32, tp::PartPower>>,
    pub orbits: BTreeMap<u32, tp::VesselOrbit>,
    /// VESSEL_STAGING, by vessel.
    pub staging: BTreeMap<u32, tp::VesselStaging>,
    /// VESSEL_COMMS, by vessel.
    pub comms: BTreeMap<u32, tp::VesselComms>,
    pub propulsion: BTreeMap<u32, tp::VesselPropulsion>,
    pub thermal: BTreeMap<u32, tp::VesselThermal>,
    pub crew: BTreeMap<u32, tp::VesselCrew>,
    pub science: BTreeMap<u32, tp::VesselScience>,
    pub control: BTreeMap<u32, tp::VesselControl>,
    pub stress: BTreeMap<u32, tp::VesselStress>,
    pub legs: BTreeMap<u32, tp::VesselLegs>,
    pub bodies: Vec<tp::Body>,
    /// The craft document open in the editor, as last sent.
    pub editor_craft: Option<tp::EditorCraft>,
    pub catalog: Option<tp::Catalog>,
    /// The craft files the server keeps, as last sent.
    pub craft_files: Option<tp::CraftFiles>,
    /// The launch being set up, as last sent.
    pub launch_setup: Option<tp::LaunchSetup>,
    /// The editor's aerodynamic analysis (EDITOR_AERO).
    pub editor_aero: Option<tp::EditorAero>,
    /// How many VesselOrbit frames have arrived for each vessel.
    pub orbit_frames: BTreeMap<u32, u32>,

    results: BTreeMap<u32, tp::CommandResult>,
    /// Every ServerMessage received after the handshake, in order.
    pub messages: Vec<tp::ServerMessage>,
}

fn open(url: &str, origin: Option<&str>) -> Result<WebSocket<MaybeTlsStream<TcpStream>>> {
    let mut request = url.into_client_request().context("bad topic URL")?;
    if let Some(origin) = origin {
        request.headers_mut().insert("Origin", origin.parse().context("bad origin")?);
    }
    let (ws, _) = tungstenite::connect(request).map_err(|e| anyhow!("WebSocket handshake with {url} failed: {e}"))?;
    if let MaybeTlsStream::Plain(s) = ws.get_ref() {
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        s.set_nodelay(true)?;
    }
    Ok(ws)
}

/// Outcome of a handshake attempt, for tests of rejection.
pub enum Handshake {
    Welcome(Box<TopicProbe>),
    Reject(tp::Reject),
}

impl TopicProbe {
    pub fn connect(url: &str, token: &str) -> Result<Self> {
        match Self::handshake(url, token, tp::PROTOCOL, None)? {
            Handshake::Welcome(p) => Ok(*p),
            Handshake::Reject(r) => bail!("nova-server rejected the topic connection: {}", r.message),
        }
    }

    pub fn handshake(url: &str, token: &str, protocol: u32, origin: Option<&str>) -> Result<Handshake> {
        let mut ws = open(url, origin)?;
        let hello = tp::ClientMessage {
            kind: Some(client_message::Kind::Hello(tp::Hello {
                protocol,
                client: "nova-scripted-client/probe".into(),
                token: token.into(),
            })),
        };
        ws.send(Message::Binary(hello.encode_to_vec().into()))?;
        let first = read(&mut ws)?.ok_or_else(|| anyhow!("closed before Welcome"))?;
        match first.events.into_iter().next().and_then(|e| e.kind) {
            Some(server_event::Kind::Welcome(welcome)) => Ok(Handshake::Welcome(Box::new(TopicProbe {
                ws,
                welcome,
                next_sub: 1,
                next_nonce: 1,
                next_command: 1,
                subs: BTreeMap::new(),
                states: BTreeMap::new(),
                clock: None,
                session: None,
                vessels: BTreeMap::new(),
                structures: BTreeMap::new(),
                tanks: BTreeMap::new(),
                power: BTreeMap::new(),
                orbits: BTreeMap::new(),
                staging: BTreeMap::new(),
                comms: BTreeMap::new(),
                propulsion: BTreeMap::new(),
                thermal: BTreeMap::new(),
                crew: BTreeMap::new(),
                science: BTreeMap::new(),
                control: BTreeMap::new(),
                stress: BTreeMap::new(),
                legs: BTreeMap::new(),
                bodies: Vec::new(),
                editor_craft: None,
                catalog: None,
                craft_files: None,
                launch_setup: None,
                editor_aero: None,
                orbit_frames: BTreeMap::new(),
                results: BTreeMap::new(),
                messages: Vec::new(),
            }))),
            Some(server_event::Kind::Reject(r)) => Ok(Handshake::Reject(r)),
            other => bail!("expected Welcome or Reject, got {other:?}"),
        }
    }

    /// The raw socket, for tests that need to misbehave.
    pub fn socket(&mut self) -> &mut WebSocket<MaybeTlsStream<TcpStream>> {
        &mut self.ws
    }

    fn send(&mut self, kind: client_message::Kind) -> Result<()> {
        let msg = tp::ClientMessage { kind: Some(kind) };
        self.ws.send(Message::Binary(msg.encode_to_vec().into())).context("sending to the topic channel")
    }

    /// Subscribe and wait for the server's first answer.
    pub fn subscribe(&mut self, kind: TopicKind, id: u32) -> Result<u32> {
        let sub = self.next_sub;
        self.next_sub += 1;
        self.subs.insert(sub, (kind, id));
        self.states.insert((kind, id), TopicState::Pending);
        self.send(client_message::Kind::Subscribe(tp::Subscribe {
            sub,
            topic: Some(tp::TopicRef { kind: kind as i32, id }),
        }))?;
        self.sync()?;
        Ok(sub)
    }

    pub fn unsubscribe(&mut self, sub: u32) -> Result<()> {
        if let Some(key) = self.subs.remove(&sub) {
            self.states.remove(&key);
        }
        self.send(client_message::Kind::Unsubscribe(tp::Unsubscribe { sub }))
    }

    /// Round-trip a Ping. The server handles inputs in one queue and writes
    /// to a connection in order, so when the Pong arrives every message the
    /// server produced before it handled the Ping has been applied. Returns
    /// the Pong's `server_time`.
    pub fn sync(&mut self) -> Result<f64> {
        let nonce = self.next_nonce;
        self.next_nonce += 1;
        self.send(client_message::Kind::Ping(tp::Ping { nonce }))?;
        loop {
            let msg = read(&mut self.ws)?.ok_or_else(|| anyhow!("the topic channel closed"))?;
            let pong = self.apply(msg);
            if let Some(p) = pong.into_iter().find(|p| p.nonce == nonce) {
                return Ok(p.server_time);
            }
        }
    }

    /// Send a command and wait for its result. The returned index is that of
    /// the ServerMessage (in `messages`) that carried the result.
    pub fn command(&mut self, op: tp::command::Op) -> Result<(tp::CommandResult, usize)> {
        let id = self.send_command(op)?;
        self.wait_result(id)
    }

    pub fn send_command(&mut self, op: tp::command::Op) -> Result<u32> {
        let id = self.next_command;
        self.next_command += 1;
        self.send(client_message::Kind::Command(tp::Command { id, op: Some(op) }))?;
        Ok(id)
    }

    pub fn wait_result(&mut self, id: u32) -> Result<(tp::CommandResult, usize)> {
        loop {
            if let Some(r) = self.results.remove(&id) {
                return Ok((r, self.messages.len() - 1));
            }
            let msg = read(&mut self.ws)?.ok_or_else(|| anyhow!("the topic channel closed"))?;
            self.apply(msg);
        }
    }

    /// Whether the server has closed the connection (reads until it does, or
    /// the read times out).
    pub fn closed_by_server(&mut self) -> bool {
        loop {
            match read(&mut self.ws) {
                Ok(Some(m)) => {
                    self.apply(m);
                }
                Ok(None) => return true,
                Err(_) => return false,
            }
        }
    }

    /// Apply one ServerMessage atomically. Returns the Pongs it carried.
    fn apply(&mut self, msg: tp::ServerMessage) -> Vec<tp::Pong> {
        let mut pongs = Vec::new();
        for event in &msg.events {
            match &event.kind {
                Some(server_event::Kind::Data(d)) => self.on_data(d),
                Some(server_event::Kind::Absent(a)) => {
                    let Some(&key) = self.subs.get(&a.sub) else { continue };
                    self.clear(key);
                    self.states.insert(key, TopicState::Absent { reason: a.reason, successor: a.successor });
                }
                Some(server_event::Kind::Result(r)) => {
                    self.results.insert(r.id, r.clone());
                }
                Some(server_event::Kind::Pong(p)) => pongs.push(*p),
                _ => {}
            }
        }
        self.messages.push(msg);
        pongs
    }

    fn clear(&mut self, (kind, id): (TopicKind, u32)) {
        match kind {
            TopicKind::Session => self.session = None,
            TopicKind::EditorCraft => self.editor_craft = None,
            TopicKind::Vessels => self.vessels.clear(),
            TopicKind::VesselStructure => {
                self.structures.remove(&id);
            }
            TopicKind::VesselTanks => {
                self.tanks.remove(&id);
            }
            TopicKind::VesselPower => {
                self.power.remove(&id);
            }
            TopicKind::VesselOrbit => {
                self.orbits.remove(&id);
            }
            TopicKind::VesselStaging => {
                self.staging.remove(&id);
            }
            TopicKind::VesselComms => {
                self.comms.remove(&id);
            }
            TopicKind::VesselPropulsion => {
                self.propulsion.remove(&id);
            }
            TopicKind::VesselThermal => {
                self.thermal.remove(&id);
            }
            TopicKind::VesselCrew => {
                self.crew.remove(&id);
            }
            TopicKind::VesselScience => {
                self.science.remove(&id);
            }
            TopicKind::VesselControl => {
                self.control.remove(&id);
            }
            TopicKind::VesselStress => {
                self.stress.remove(&id);
                self.legs.remove(&id);
            }
            _ => {}
        }
    }

    fn on_data(&mut self, d: &tp::TopicData) {
        let Some(&key) = self.subs.get(&d.sub) else { return };
        let (_, id) = key;
        match &d.payload {
            Some(topic_data::Payload::Clock(c)) => {
                if self.clock.is_some_and(|old| old.epoch != c.epoch) {
                    // A new timeline: nothing held from the old one is valid.
                    let others: Vec<_> = self.states.keys().copied().filter(|(k, _)| *k != TopicKind::Clock).collect();
                    for k in others {
                        self.clear(k);
                        self.states.insert(k, TopicState::Pending);
                    }
                }
                self.clock = Some(*c);
            }
            Some(topic_data::Payload::Session(s)) => self.session = Some(*s),
            Some(topic_data::Payload::Vessels(list)) => {
                if !d.delta {
                    self.vessels.clear();
                } else {
                    for r in &list.removed {
                        self.vessels.remove(r);
                    }
                }
                for v in &list.vessels {
                    self.vessels.insert(v.id, v.clone());
                }
            }
            Some(topic_data::Payload::Structure(s)) => {
                self.structures.insert(id, s.clone());
            }
            Some(topic_data::Payload::Tanks(t)) => {
                let held = self.tanks.entry(id).or_default();
                if !d.delta {
                    held.clear();
                } else {
                    for r in &t.removed {
                        held.remove(r);
                    }
                }
                for p in &t.parts {
                    held.insert(p.part, p.clone());
                }
            }
            Some(topic_data::Payload::Power(t)) => {
                let held = self.power.entry(id).or_default();
                if !d.delta {
                    held.clear();
                } else {
                    for r in &t.removed {
                        held.remove(r);
                    }
                }
                for p in &t.parts {
                    held.insert(p.part, p.clone());
                }
            }
            Some(topic_data::Payload::Orbit(o)) => {
                self.orbits.insert(id, o.clone());
                *self.orbit_frames.entry(id).or_default() += 1;
            }
            Some(topic_data::Payload::Staging(s)) => {
                self.staging.insert(id, s.clone());
            }
            Some(topic_data::Payload::Comms(c)) => {
                self.comms.insert(id, c.clone());
            }
            Some(topic_data::Payload::Propulsion(p)) => {
                self.propulsion.insert(id, p.clone());
            }
            Some(topic_data::Payload::Thermal(t)) => {
                self.thermal.insert(id, t.clone());
            }
            Some(topic_data::Payload::Crew(c)) => {
                self.crew.insert(id, c.clone());
            }
            Some(topic_data::Payload::Science(c)) => {
                self.science.insert(id, c.clone());
            }
            Some(topic_data::Payload::Control(c)) => {
                self.control.insert(id, c.clone());
            }
            Some(topic_data::Payload::Stress(s)) => {
                self.stress.insert(id, s.clone());
            }
            Some(topic_data::Payload::Legs(l)) => {
                self.legs.insert(id, l.clone());
            }
            Some(topic_data::Payload::Bodies(b)) => self.bodies = b.bodies.clone(),
            Some(topic_data::Payload::EditorCraft(c)) => self.editor_craft = Some(c.clone()),
            Some(topic_data::Payload::Catalog(c)) => self.catalog = Some(c.clone()),
            Some(topic_data::Payload::CraftFiles(c)) => self.craft_files = Some(c.clone()),
            Some(topic_data::Payload::LaunchSetup(l)) => self.launch_setup = Some(l.clone()),
            Some(topic_data::Payload::EditorAero(a)) => self.editor_aero = Some(a.clone()),
            None => return,
        }
        self.states.insert(key, TopicState::Live);
    }

    // ---- Reading values the way a view does --------------------------------

    /// Wait until the server states the clock anew. With a lockstep clock
    /// that nobody steps, that is what a client's leaving looks like: the
    /// server holds the clock and says where. Call it once every frame of
    /// the last step has been seen (after a `sync`).
    pub fn wait_clock_restated(&mut self) -> Result<()> {
        let stated = self.clock.map(|c| c.server_time);
        for _ in 0..1000 {
            self.sync()?;
            if self.clock.map(|c| c.server_time) != stated {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        bail!("the server did not state its clock again")
    }

    /// UT now, by the protocol's formula, given server monotonic time `now`.
    pub fn ut_at(&self, server_now: f64) -> Option<f64> {
        let c = self.clock?;
        let rate = if c.paused { 0.0 } else { c.rate };
        Some(c.ut + rate * (server_now - c.server_time).max(0.0))
    }

    /// Litres of `resource` in a vessel at `ut`, summed over its tanks.
    pub fn amount(&self, vessel: u32, resource: &str, ut: f64) -> f64 {
        self.tanks
            .get(&vessel)
            .into_iter()
            .flat_map(|parts| parts.values())
            .flat_map(|p| &p.tanks)
            .filter(|s| s.resource == resource)
            .filter_map(|s| s.amount.as_ref())
            .map(|r| sample(r, ut))
            .sum()
    }

    /// The first battery on a vessel, in part id order.
    pub fn battery(&self, vessel: u32) -> Option<&tp::BatteryCharge> {
        self.power.get(&vessel)?.values().find_map(|p| p.battery.as_ref())
    }

    /// The first device of `kind` on a vessel, in part id order.
    pub fn device(&self, vessel: u32, kind: tp::PowerDeviceKind) -> Option<&tp::PowerDevice> {
        self.power.get(&vessel)?.values().flat_map(|p| &p.devices).find(|d| d.kind == kind as i32)
    }

    /// Tank `index` of a part's tank volume.
    pub fn tank(&self, vessel: u32, part: u32, index: u32) -> Option<&tp::Tank> {
        self.tanks.get(&vessel)?.get(&part)?.tanks.iter().find(|t| t.index == index)
    }
}

/// `v(t) = clamp(value + rate * max(0, t - ut), min, max)`.
pub fn sample(r: &tp::Ramp, ut: f64) -> f64 {
    let mut v = r.value + r.rate * (ut - r.ut).max(0.0);
    if let Some(min) = r.min {
        v = v.max(min);
    }
    if let Some(max) = r.max {
        v = v.min(max);
    }
    v
}

/// Read one ServerMessage. `Ok(None)` when the server closed the socket.
fn read(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>) -> Result<Option<tp::ServerMessage>> {
    loop {
        match ws.read() {
            Ok(Message::Binary(bytes)) => {
                return tp::ServerMessage::decode(bytes.as_ref()).map(Some).context("undecodable ServerMessage");
            }
            Ok(Message::Close(_)) => return Ok(None),
            Ok(_) => {}
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => return Ok(None),
            Err(tungstenite::Error::Protocol(_)) => return Ok(None),
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::BrokenPipe) =>
            {
                return Ok(None)
            }
            Err(e) => return Err(e).context("reading the topic channel"),
        }
    }
}
