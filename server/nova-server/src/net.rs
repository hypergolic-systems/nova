//! IO at the edge: the listeners (control, topics, and with development
//! commands the debug channel), the real-time channel's UDP socket, one
//! task per connection, and the single loop that feeds [`Core`]. Nothing here knows what the messages mean,
//! except the two things handled outside the core: KSP's log, and the
//! debug channel's relays of evaluation and screenshots to KSP.
//!
//! A connection is a reader task and a writer task joined to the core loop by
//! channels. The channel to a connection's writer is bounded: a peer that
//! stops reading is disconnected when it fills, so it cannot make the server
//! hold unbounded memory or stall anyone else.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use nova_proto::{control as cp, debug as dp, framing, realtime as rp, topics as tp};
use prost::Message as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;

use crate::core::{Core, Input, Output};
use crate::journal::{FileSink, Recorder};
use crate::ksp_log::KspLogFile;
use crate::meshes::{resolve_report, MeshLibrary};
use crate::pieces::Assembler;
use crate::topics::ConnId;

/// Path of the topic channel on the topics listener.
pub const TOPICS_PATH: &str = "/topics";
/// Messages queued for one connection before it is considered stuck.
const OUT_QUEUE: usize = 1024;
/// A topic client pings every 5 s; one silent for this long is gone.
const TOPIC_IDLE: Duration = Duration::from_secs(30);
/// Largest topic-channel message accepted from a client.
const TOPIC_MAX_MESSAGE: usize = 1 << 20;
/// How long a relay to KSP (evaluation, screenshot) waits for its answer
/// when the request does not say.
const RELAY_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest a request may ask a relay to wait.
const RELAY_TIMEOUT_MAX: Duration = Duration::from_secs(600);
/// Relays waiting for KSP at once, over every debug connection.
const RELAYS_MAX: usize = 256;
/// The largest datagram the real-time channel takes from a client
/// (proto/nova_realtime.proto); anything larger is dropped.
pub const REALTIME_MAX_DATAGRAM: usize = 1024;

#[derive(Clone, Debug)]
pub struct Options {
    pub dev: bool,
    /// Extra `Origin` values allowed on the topic channel, exact match.
    pub allowed_origins: Vec<String>,
    /// How long to wait for the control client to come back before exiting.
    pub linger: Duration,
    /// Exit when standard input reaches end of file (the parent died).
    pub watch_stdin: bool,
    /// The server's data directory: KSP's log is written to `ksp.log` in it.
    pub data_dir: PathBuf,
    /// Feed the core's ticks as fast as it takes them, not at the wall
    /// clock's pace (tests and the harness).
    pub fast_clock: bool,
    /// Tick only when the client has sent a sample for a tick not yet run
    /// and has answered every request for ground, then at once, as many as
    /// it asked for (tests: the scripted client moves the clock itself, so
    /// that what it sends between ticks lands between the same ticks on
    /// every run). With no control client (the debug channel's `Run`) the
    /// clock is paced as without it. A request for ground left unanswered
    /// (or answered and refused) freezes the clock: requests expire by
    /// ticks. Tests only: main refuses it without development commands.
    pub lockstep: bool,
}

/// Paces the core's ticks (architecture §6): `Core::ticks_per_second` of
/// them a second of wall time. A late tick is fired at once and the next
/// counted from it, so that a slow core slows the game and never makes it
/// skip a step or run a burst to catch up.
struct Pacer {
    next: Option<tokio::time::Instant>,
}

/// The wall time between ticks at `per_second`, if it is one.
fn period(per_second: f64) -> Option<Duration> {
    if !(per_second.is_finite() && per_second > 0.0) {
        return None;
    }
    Duration::try_from_secs_f64(1.0 / per_second).ok()
}

impl Pacer {
    /// When the next tick is due, if the clock runs at all.
    fn due(&mut self, per_second: Option<f64>, fast: bool) -> Option<tokio::time::Instant> {
        let Some(per_second) = per_second.filter(|r| r.is_finite() && *r > 0.0) else {
            self.next = None;
            return None;
        };
        let now = tokio::time::Instant::now();
        if fast {
            return Some(now);
        }
        // A period that cannot be a Duration, or a time that cannot be an
        // Instant, is a clock that does not tick.
        let Some(due) = period(per_second).and_then(|p| now.checked_add(p)) else {
            self.next = None;
            return None;
        };
        let next = *self.next.get_or_insert(due);
        // A rate that went up must not wait out the old, longer period.
        Some(next.min(due))
    }

    /// The tick due at `due` has fired: the next is a period on from it,
    /// or now if the core took longer than that.
    fn fired(&mut self, due: tokio::time::Instant, per_second: Option<f64>) {
        let now = tokio::time::Instant::now();
        self.next = per_second.and_then(period).and_then(|p| due.checked_add(p)).map(|next| next.max(now));
    }
}

pub struct Listeners {
    pub control: TcpListener,
    pub topics: TcpListener,
    /// The debug channel (proto/nova_debug.proto): only with development
    /// commands on.
    pub debug: Option<TcpListener>,
    /// The real-time channel (proto/nova_realtime.proto).
    pub realtime: UdpSocket,
}

impl Listeners {
    /// Bind the listeners on the one address `ip`, never on every
    /// interface. Port 0 picks a free one. `debug_port` is `None` when
    /// development commands are off: then there is no debug listener.
    pub async fn bind(ip: std::net::IpAddr, control_port: u16, topics_port: u16, debug_port: Option<u16>, realtime_port: u16) -> std::io::Result<Self> {
        let control = TcpListener::bind(SocketAddr::from((ip, control_port))).await?;
        let topics = TcpListener::bind(SocketAddr::from((ip, topics_port))).await?;
        let debug = match debug_port {
            Some(port) => Some(TcpListener::bind(SocketAddr::from((ip, port))).await?),
            None => None,
        };
        let realtime = UdpSocket::bind(SocketAddr::from((ip, realtime_port))).await?;
        Ok(Listeners { control, topics, debug, realtime })
    }
}

/// A real-time datagram, if the core is to see it: one of at most
/// [`REALTIME_MAX_DATAGRAM`] bytes that decodes as a `ClientPacket` and
/// carries `key`, the key of the welcomed control client's session. Anything
/// else (no session, another key, bytes that are not one, too many) is
/// `None`: dropped without a word, never a panic.
pub fn accept_datagram(bytes: &[u8], key: Option<u64>) -> Option<rp::ClientPacket> {
    let key = key?;
    if bytes.len() > REALTIME_MAX_DATAGRAM {
        return None;
    }
    let packet = rp::ClientPacket::decode(bytes).ok()?;
    (packet.session_key == key).then_some(packet)
}

/// An accepted connection on `listener`, or never when there is none.
async fn accept_if(listener: &Option<TcpListener>) -> std::io::Result<(TcpStream, SocketAddr)> {
    match listener {
        Some(l) => l.accept().await,
        None => std::future::pending().await,
    }
}

enum Event {
    Input(Input),
    Stop(String),
}

enum Out {
    Bytes(Vec<u8>),
    Close,
}

/// Whether a WebSocket handshake with this `Origin` header may proceed.
///
/// Any page in a browser on this machine can reach a loopback socket, so the
/// origin is checked as well as the token. Allowed: no header at all (not a
/// browser), a page served from this machine, and whatever the mod names
/// with `--allow-origin`. Development mode allows everything.
pub fn origin_allowed(origin: Option<&str>, dev: bool, extra: &[String]) -> bool {
    let Some(origin) = origin else { return true };
    if dev || extra.iter().any(|o| o == origin) {
        return true;
    }
    let Some(rest) = origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")) else {
        return false;
    };
    let host = match rest.strip_prefix('[') {
        // [::1]:port
        Some(v6) => match v6.split_once(']') {
            Some((h, tail)) if tail.is_empty() || tail.starts_with(':') => h,
            _ => return false,
        },
        None => rest.split(':').next().unwrap_or(""),
    };
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

async fn write_loop<W: AsyncWriteExt + Unpin>(mut w: W, mut rx: mpsc::Receiver<Out>) {
    while let Some(out) = rx.recv().await {
        match out {
            Out::Bytes(b) => {
                if w.write_all(&b).await.is_err() {
                    break;
                }
            }
            Out::Close => break,
        }
    }
    let _ = w.shutdown().await;
}

async fn control_conn(id: ConnId, stream: TcpStream, events: mpsc::Sender<Event>, rx: mpsc::Receiver<Out>) {
    let _ = stream.set_nodelay(true);
    let (mut r, w) = stream.into_split();
    let _ = events.send(Event::Input(Input::ControlOpened(id))).await;

    let reader_events = events.clone();
    let reader = tokio::spawn(async move {
        let mut pieces = Assembler::default();
        loop {
            let mut head = [0u8; 4];
            if r.read_exact(&mut head).await.is_err() {
                break; // closed
            }
            let len = match framing::check_len(u32::from_le_bytes(head)) {
                Ok(len) => len,
                Err(e) => {
                    log::warn!(target: "control", "connection {id}: {e}");
                    break;
                }
            };
            let mut body = vec![0u8; len];
            if r.read_exact(&mut body).await.is_err() {
                break;
            }
            let taken = match cp::ClientToServer::decode(body.as_slice()) {
                Ok(msg) => pieces.take(msg),
                Err(e) => Err(format!("undecodable message: {e}")),
            };
            match taken {
                Ok(Some(msg)) => {
                    if reader_events.send(Event::Input(Input::Control(id, msg))).await.is_err() {
                        break;
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    log::warn!(target: "control", "connection {id}: {e}");
                    break;
                }
            }
        }
        let _ = reader_events.send(Event::Input(Input::ControlClosed(id))).await;
    });

    // The writer ends when the core closes the connection or drops it.
    write_loop(w, rx).await;
    reader.abort();
    let _ = events.send(Event::Input(Input::ControlClosed(id))).await;
}

/// A debug connection: framed as the control channel, `DebugRequest` in,
/// `DebugResponse` out. A frame that does not decode ends it.
async fn debug_conn(id: ConnId, stream: TcpStream, events: mpsc::Sender<Event>, rx: mpsc::Receiver<Out>) {
    let _ = stream.set_nodelay(true);
    let (mut r, w) = stream.into_split();
    let _ = events.send(Event::Input(Input::DebugOpened(id))).await;

    let reader_events = events.clone();
    let reader = tokio::spawn(async move {
        loop {
            let mut head = [0u8; 4];
            if r.read_exact(&mut head).await.is_err() {
                break;
            }
            let len = match framing::check_len(u32::from_le_bytes(head)) {
                Ok(len) => len,
                Err(e) => {
                    log::warn!(target: "debug", "connection {id}: {e}");
                    break;
                }
            };
            let mut body = vec![0u8; len];
            if r.read_exact(&mut body).await.is_err() {
                break;
            }
            match dp::DebugRequest::decode(body.as_slice()) {
                Ok(msg) => {
                    if reader_events.send(Event::Input(Input::Debug(id, msg))).await.is_err() {
                        break;
                    }
                }
                Err(e) => {
                    log::warn!(target: "debug", "connection {id}: undecodable message: {e}");
                    break;
                }
            }
        }
        let _ = reader_events.send(Event::Input(Input::DebugClosed(id))).await;
    });

    write_loop(w, rx).await;
    reader.abort();
    let _ = events.send(Event::Input(Input::DebugClosed(id))).await;
}

async fn topic_conn(
    id: ConnId,
    stream: TcpStream,
    opts: Options,
    events: mpsc::Sender<Event>,
    mut rx: mpsc::Receiver<Out>,
) {
    let _ = stream.set_nodelay(true);
    let check = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        let refuse = |status: StatusCode, why: &str| {
            let mut r = ErrorResponse::new(Some(why.to_string()));
            *r.status_mut() = status;
            Err(r)
        };
        if req.uri().path() != TOPICS_PATH {
            return refuse(StatusCode::NOT_FOUND, "not found");
        }
        let origin = match req.headers().get("origin").map(|v| v.to_str()) {
            None => None,
            Some(Ok(o)) => Some(o),
            Some(Err(_)) => return refuse(StatusCode::FORBIDDEN, "origin not allowed"),
        };
        if !origin_allowed(origin, opts.dev, &opts.allowed_origins) {
            log::warn!(target: "topics", "refusing WebSocket from origin {origin:?}");
            return refuse(StatusCode::FORBIDDEN, "origin not allowed");
        }
        Ok(resp)
    };
    let config = WebSocketConfig::default().max_message_size(Some(TOPIC_MAX_MESSAGE)).max_frame_size(Some(TOPIC_MAX_MESSAGE));
    let handshake = tokio_tungstenite::accept_hdr_async_with_config(stream, check, Some(config));
    let ws = match tokio::time::timeout(Duration::from_secs(10), handshake).await {
        Ok(Ok(ws)) => ws,
        Ok(Err(e)) => {
            log::debug!(target: "topics", "connection {id}: handshake failed: {e}");
            return;
        }
        Err(_) => return,
    };
    let (mut sink, mut stream) = ws.split();
    let _ = events.send(Event::Input(Input::TopicOpened(id))).await;

    let reader_events = events.clone();
    let reader = tokio::spawn(async move {
        loop {
            let msg = match tokio::time::timeout(TOPIC_IDLE, stream.next()).await {
                Ok(Some(Ok(msg))) => msg,
                Ok(Some(Err(e))) => {
                    log::debug!(target: "topics", "connection {id}: {e}");
                    break;
                }
                Ok(None) => break,
                Err(_) => {
                    log::info!(target: "topics", "connection {id}: silent for {TOPIC_IDLE:?}; dropping it");
                    break;
                }
            };
            match msg {
                Message::Binary(bytes) => match tp::ClientMessage::decode(bytes.as_ref()) {
                    Ok(m) => {
                        if reader_events.send(Event::Input(Input::Topic(id, m))).await.is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        log::warn!(target: "topics", "connection {id}: undecodable message: {e}");
                        break;
                    }
                },
                Message::Text(_) => {
                    log::warn!(target: "topics", "connection {id}: text message (protocol error)");
                    break;
                }
                Message::Close(_) => break,
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
            }
        }
        let _ = reader_events.send(Event::Input(Input::TopicClosed(id))).await;
    });

    while let Some(out) = rx.recv().await {
        match out {
            Out::Bytes(b) => {
                if sink.send(Message::Binary(b.into())).await.is_err() {
                    break;
                }
            }
            Out::Close => break,
        }
    }
    let _ = sink.close().await;
    reader.abort();
    let _ = events.send(Event::Input(Input::TopicClosed(id))).await;
}

struct Router {
    control: HashMap<ConnId, mpsc::Sender<Out>>,
    topics: HashMap<ConnId, mpsc::Sender<Out>>,
    debug: HashMap<ConnId, mpsc::Sender<Out>>,
}

impl Router {
    /// Deliver one output. Returns inputs to feed back to the core:
    /// connections dropped here because their queue was full.
    fn route(&mut self, out: Output) -> Vec<Input> {
        let mut follow_up = Vec::new();
        for (conn, msg) in out.control {
            let Some(tx) = self.control.get(&conn) else { continue };
            if tx.try_send(Out::Bytes(framing::encode(&msg))).is_err() {
                log::warn!(target: "control", "connection {conn} is not reading; dropping it");
                self.control.remove(&conn);
                follow_up.push(Input::ControlClosed(conn));
            }
        }
        for conn in out.close_control {
            if let Some(tx) = self.control.remove(&conn) {
                let _ = tx.try_send(Out::Close);
            }
        }
        for (conn, msg) in out.topics {
            let Some(tx) = self.topics.get(&conn) else { continue };
            if tx.try_send(Out::Bytes(msg.encode_to_vec())).is_err() {
                log::warn!(target: "topics", "connection {conn} is not reading; dropping it");
                self.topics.remove(&conn);
                follow_up.push(Input::TopicClosed(conn));
            }
        }
        for conn in out.close_topics {
            if let Some(tx) = self.topics.remove(&conn) {
                let _ = tx.try_send(Out::Close);
            }
        }
        for (conn, msg) in out.debug {
            follow_up.extend(self.send_debug(conn, &msg));
        }
        for conn in out.close_debug {
            if let Some(tx) = self.debug.remove(&conn) {
                let _ = tx.try_send(Out::Close);
            }
        }
        follow_up
    }

    /// One response to a debug peer; the peer is dropped if it is not
    /// reading.
    fn send_debug(&mut self, conn: ConnId, msg: &dp::DebugResponse) -> Option<Input> {
        let tx = self.debug.get(&conn)?;
        if tx.try_send(Out::Bytes(framing::encode(msg))).is_err() {
            log::warn!(target: "debug", "connection {conn} is not reading; dropping it");
            self.debug.remove(&conn);
            return Some(Input::DebugClosed(conn));
        }
        None
    }
}

/// A debug peer's request relayed to KSP, waiting for its answer.
struct Relay {
    conn: ConnId,
    request: u32,
    deadline: tokio::time::Instant,
    what: &'static str,
}

/// The debug channel's relays to KSP (`DevEval`, `DevScreenshot`): outside
/// the core, like KSP's log, since they do not touch the world. Each
/// relayed request gets an id of the server's; the answer goes back to the
/// debug peer that asked, under its own request id.
#[derive(Default)]
struct Relays {
    next: u32,
    waiting: BTreeMap<u32, Relay>,
    /// Debug connections the core has welcomed.
    welcomed: HashSet<ConnId>,
}

impl Relays {
    fn answer(router: &mut Router, conn: ConnId, request: u32, kind: dp::debug_response::Kind) -> Option<Input> {
        router.send_debug(conn, &dp::DebugResponse { id: request, kind: Some(kind) })
    }

    /// A debug request to relay; `ksp` is the welcomed control connection.
    fn relay(&mut self, router: &mut Router, ksp: Option<ConnId>, conn: ConnId, req: dp::DebugRequest) -> Vec<Input> {
        use dp::debug_request::Kind;
        let (what, timeout_ms) = match &req.kind {
            Some(Kind::Eval(e)) => ("evaluation", e.timeout_ms),
            Some(Kind::Screenshot(s)) => ("screenshot", s.timeout_ms),
            _ => return Vec::new(),
        };
        let error = |router: &mut Router, why: String| Self::answer(router, conn, req.id, dp::debug_response::Kind::Error(why));
        let Some(ksp) = ksp else {
            return error(router, format!("no KSP is attached: there is nothing to ask for a {what}")).into_iter().collect();
        };
        if self.waiting.len() >= RELAYS_MAX {
            return error(router, format!("{RELAYS_MAX} requests to KSP are already waiting")).into_iter().collect();
        }
        self.next = self.next.wrapping_add(1).max(1);
        let id = self.next;
        let kind = match req.kind {
            Some(Kind::Eval(e)) => cp::server_to_client::Kind::DevEval(cp::DevEval { id, code: e.code, depth: e.depth, max_bytes: e.max_bytes }),
            Some(Kind::Screenshot(s)) => cp::server_to_client::Kind::DevScreenshot(cp::DevScreenshot { id, max_width: s.max_width }),
            _ => return Vec::new(),
        };
        let timeout = if timeout_ms == 0 { RELAY_TIMEOUT } else { Duration::from_millis(timeout_ms.into()).min(RELAY_TIMEOUT_MAX) };
        let Some(tx) = router.control.get(&ksp) else {
            return error(router, format!("no KSP is attached: there is nothing to ask for a {what}")).into_iter().collect();
        };
        if tx.try_send(Out::Bytes(framing::encode(&cp::ServerToClient { kind: Some(kind) }))).is_err() {
            log::warn!(target: "control", "connection {ksp} is not reading; dropping it");
            router.control.remove(&ksp);
            let mut follow = vec![Input::ControlClosed(ksp)];
            follow.extend(error(router, "KSP is not reading its connection".into()));
            return follow;
        }
        log::debug!(target: "debug", "relayed {what} {id} for debug connection {conn} (request {})", req.id);
        self.waiting.insert(id, Relay { conn, request: req.id, deadline: tokio::time::Instant::now() + timeout, what });
        Vec::new()
    }

    /// KSP's answer to a relayed request. One nobody waits for (it came
    /// too late) is dropped.
    fn answered(&mut self, router: &mut Router, id: u32, kind: dp::debug_response::Kind) -> Option<Input> {
        let Some(relay) = self.waiting.remove(&id) else {
            log::debug!(target: "debug", "KSP answered request {id}, which nobody waits for any more");
            return None;
        };
        Self::answer(router, relay.conn, relay.request, kind)
    }

    fn next_deadline(&self) -> Option<tokio::time::Instant> {
        self.waiting.values().map(|r| r.deadline).min()
    }

    /// Answer every relay past its deadline with an error.
    fn expire(&mut self, router: &mut Router, now: tokio::time::Instant) -> Vec<Input> {
        let late: Vec<u32> = self.waiting.iter().filter(|(_, r)| r.deadline <= now).map(|(id, _)| *id).collect();
        let mut follow = Vec::new();
        for id in late {
            if let Some(r) = self.waiting.remove(&id) {
                let why = format!("KSP did not answer the {} in time", r.what);
                follow.extend(Self::answer(router, r.conn, r.request, dp::debug_response::Kind::Error(why)));
            }
        }
        follow
    }

    /// KSP went away: nothing it was asked will be answered.
    fn abandon(&mut self, router: &mut Router) -> Vec<Input> {
        let mut follow = Vec::new();
        for (_, r) in std::mem::take(&mut self.waiting) {
            let why = format!("KSP disconnected before answering the {}", r.what);
            follow.extend(Self::answer(router, r.conn, r.request, dp::debug_response::Kind::Error(why)));
        }
        follow
    }
}

/// 128 random bits as hex: a server's token and instance. `RandomState` is
/// seeded by the operating system.
pub fn random_hex() -> String {
    use std::hash::{BuildHasher, Hasher};
    let word = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(std::process::id() as u64);
        h.finish()
    };
    format!("{:016x}{:016x}", word(), word())
}

/// What a [`serve_debug_only`] handler does with a request: answer it, or
/// answer it and end the loop.
pub enum DebugOnly {
    Answer(dp::debug_response::Kind),
    Stop(dp::debug_response::Kind),
}

/// What [`serve_debug_only`] serves its peers from.
pub trait DebugOnlyHandler {
    /// A welcomed debug peer's request (`Hello` is answered by the loop).
    fn debug(&mut self, peer: ConnId, request: dp::debug_request::Kind) -> DebugOnly;
    /// A topic connection's `TopicOpened`, `Topic` or `TopicClosed`, under
    /// the loop's id for it.
    fn topic(&mut self, input: Input);
    /// What is to go to topic connections, and which to close, since this was
    /// last asked: asked after every call above.
    fn topic_out(&mut self) -> (Vec<(ConnId, tp::ServerMessage)>, Vec<ConnId>);
}

/// The debug channel, and the topic channel when `topics` is given, for a
/// process with no core loop of its own (a stopped replay, `nova-server
/// replay --until`): the same listeners, framing and connections as
/// [`run`]'s (`opts` as there, for the topic channel's Origin rule). `Hello`
/// on the debug channel is answered here (the protocol and `token` checked,
/// `welcome` sent); every later request of a welcomed peer goes to the
/// handler, and its answer goes back under the request's id. Topic
/// connections go to the handler whole, and what it has for them is written
/// to them. Returns when the handler says [`DebugOnly::Stop`] (its answer
/// sent first) or on SIGTERM / SIGINT, with the reason.
pub async fn serve_debug_only<H: DebugOnlyHandler>(listener: TcpListener, topics: Option<TcpListener>, opts: Options, token: &str, welcome: dp::Welcome, handler: &mut H) -> String {
    use dp::debug_response::Kind as Resp;
    let (events_tx, mut events) = mpsc::channel::<Event>(4096);
    let mut peers: HashMap<ConnId, (mpsc::Sender<Out>, bool)> = HashMap::new();
    let mut router = Router { control: HashMap::new(), topics: HashMap::new(), debug: HashMap::new() };
    let mut tasks = Vec::new();
    let mut next_conn: ConnId = 1;
    let send = |peers: &mut HashMap<ConnId, (mpsc::Sender<Out>, bool)>, conn: ConnId, id: u32, kind: Resp| {
        if let Some((tx, _)) = peers.get(&conn) {
            if tx.try_send(Out::Bytes(framing::encode(&dp::DebugResponse { id, kind: Some(kind) }))).is_err() {
                log::warn!(target: "debug", "connection {conn} is not reading; dropping it");
                peers.remove(&conn);
            }
        }
    };
    // What the handler has for topic connections, written; a connection
    // that is not reading is dropped and the handler told.
    let flush = |router: &mut Router, handler: &mut H| loop {
        let (topics, close_topics) = handler.topic_out();
        if topics.is_empty() && close_topics.is_empty() {
            break;
        }
        let follow = router.route(Output { topics, close_topics, ..Output::default() });
        for input in follow {
            handler.topic(input);
        }
    };
    let signal = async {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            match (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) {
                (Ok(mut term), Ok(mut int)) => tokio::select! {
                    _ = term.recv() => {}
                    _ = int.recv() => {}
                },
                _ => std::future::pending().await,
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
    };
    tokio::pin!(signal);
    let reason = loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                let id = next_conn;
                next_conn += 1;
                let (tx, rx) = mpsc::channel(OUT_QUEUE);
                peers.insert(id, (tx, false));
                tasks.push(tokio::spawn(debug_conn(id, stream, events_tx.clone(), rx)));
            }
            accepted = accept_if(&topics) => {
                let Ok((stream, _)) = accepted else { continue };
                let id = next_conn;
                next_conn += 1;
                let (tx, rx) = mpsc::channel(OUT_QUEUE);
                router.topics.insert(id, tx);
                tasks.push(tokio::spawn(topic_conn(id, stream, opts.clone(), events_tx.clone(), rx)));
            }
            _ = &mut signal => break "signal".to_string(),
            event = events.recv() => match event {
                Some(Event::Input(Input::Debug(conn, req))) => {
                    let Some(&(_, welcomed)) = peers.get(&conn) else { continue };
                    let id = req.id;
                    match (welcomed, req.kind) {
                        (false, Some(dp::debug_request::Kind::Hello(hello))) => {
                            let refusal = if hello.protocol != dp::PROTOCOL {
                                Some(format!("nova-server speaks debug protocol {}, this peer speaks {}", dp::PROTOCOL, hello.protocol))
                            } else if hello.token != token {
                                Some("wrong token".to_string())
                            } else {
                                None
                            };
                            match refusal {
                                Some(message) => {
                                    log::warn!(target: "debug", "rejecting debug connection {conn}: {message}");
                                    send(&mut peers, conn, id, Resp::Reject(dp::Reject { message }));
                                    if let Some((tx, _)) = peers.remove(&conn) {
                                        let _ = tx.try_send(Out::Close);
                                    }
                                }
                                None => {
                                    let client: String = hello.client.chars().take(200).collect();
                                    log::info!(target: "debug", "debug peer {conn} connected: {client:?}");
                                    if let Some(p) = peers.get_mut(&conn) {
                                        p.1 = true;
                                    }
                                    send(&mut peers, conn, id, Resp::Welcome(welcome.clone()));
                                }
                            }
                        }
                        (false, _) => {
                            send(&mut peers, conn, id, Resp::Reject(dp::Reject { message: "the first request must be Hello".into() }));
                            if let Some((tx, _)) = peers.remove(&conn) {
                                let _ = tx.try_send(Out::Close);
                            }
                        }
                        (true, Some(dp::debug_request::Kind::Hello(_))) => {
                            send(&mut peers, conn, id, Resp::Error("this connection has already said Hello".into()));
                        }
                        (true, None) => send(&mut peers, conn, id, Resp::Error("a request with nothing in it".into())),
                        (true, Some(kind)) => {
                            let answer = handler.debug(conn, kind);
                            flush(&mut router, handler);
                            match answer {
                                DebugOnly::Answer(answer) => send(&mut peers, conn, id, answer),
                                DebugOnly::Stop(answer) => {
                                    send(&mut peers, conn, id, answer);
                                    break "stopped by a debug peer".to_string();
                                }
                            }
                        }
                    }
                }
                Some(Event::Input(Input::DebugClosed(conn))) => {
                    peers.remove(&conn);
                }
                Some(Event::Input(input @ (Input::TopicOpened(_) | Input::Topic(..) | Input::TopicClosed(_)))) => {
                    if let Input::TopicClosed(conn) = &input {
                        // Reported by both of its tasks: the handler hears it once.
                        if router.topics.remove(conn).is_none() {
                            continue;
                        }
                    }
                    handler.topic(input);
                    flush(&mut router, handler);
                }
                Some(_) => {}
                None => break "the debug channel's loop ended".to_string(),
            }
        }
    };
    // What was answered is written before the connections go.
    for (_, (tx, _)) in peers.drain() {
        let _ = tx.try_send(Out::Close);
    }
    for (_, tx) in router.topics.drain() {
        let _ = tx.try_send(Out::Close);
    }
    drop(events);
    for task in tasks {
        let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
    }
    reason
}

/// Serve until told to stop. Returns the reason. `meshes` is the library
/// the model files KSP's mesh reports name are read through: the one the
/// catalogue was built with ([`crate::catalog::Catalog::from_dirs_keeping`]),
/// so that a model is parsed once in the server's life. `recorder`, where
/// the server records (development commands, `Config.journal`), is given
/// every input the core is, after it (the black box's journals).
pub async fn run(mut core: Core, listeners: Listeners, opts: Options, mut meshes: MeshLibrary, start: Instant, mut recorder: Option<Recorder<FileSink>>) -> String {
    let (events_tx, mut events) = mpsc::channel::<Event>(4096);
    let mut router = Router { control: HashMap::new(), topics: HashMap::new(), debug: HashMap::new() };
    let mut relays = Relays::default();
    let mut pacer = Pacer { next: None };
    let mut next_conn: ConnId = 1;
    // KSP's log (`KspLog`) never reaches the core: it is written here, for
    // the connection the core last welcomed, and the file starts again with
    // each Welcome.
    let mut ksp_log = KspLogFile::new(&opts.data_dir);
    let mut log_conn: Option<ConnId> = None;
    // The model files KSP's mesh reports name are read here (`meshes`),
    // before the core sees the report (plan Decision 20): the core holds
    // triangles only.

    if opts.watch_stdin {
        // A plain thread: a blocked read of stdin must not keep the runtime
        // from shutting down.
        let tx = events_tx.clone();
        std::thread::spawn(move || {
            use std::io::Read;
            let mut buf = [0u8; 256];
            let mut stdin = std::io::stdin().lock();
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            let _ = tx.blocking_send(Event::Stop("the parent process closed standard input".into()));
        });
    }
    {
        let tx = events_tx.clone();
        tokio::spawn(async move {
            #[cfg(unix)]
            {
                use tokio::signal::unix::{signal, SignalKind};
                let (Ok(mut term), Ok(mut int)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt()))
                else {
                    return;
                };
                tokio::select! {
                    _ = term.recv() => {}
                    _ = int.recv() => {}
                }
            }
            #[cfg(not(unix))]
            {
                let _ = tokio::signal::ctrl_c().await;
            }
            let _ = tx.send(Event::Stop("signal".into())).await;
        });
    }

    // The real-time channel: the welcomed control connection's session key,
    // and where its datagrams last came from (architecture §4).
    let mut realtime_key: Option<(ConnId, u64)> = None;
    let mut realtime_peer: Option<SocketAddr> = None;
    // Larger than any datagram a client may send, so a larger one is seen
    // for what it is and not cut to size.
    let mut datagram = vec![0u8; 65_536];

    let mut had_control = false;
    let mut deadline: Option<tokio::time::Instant> = None;
    let reason = loop {
        let linger = async {
            match deadline {
                Some(d) => tokio::time::sleep_until(d).await,
                None => std::future::pending().await,
            }
        };
        let relay_deadline = relays.next_deadline();
        let relay_timeout = async {
            match relay_deadline {
                Some(d) => tokio::time::sleep_until(d).await,
                None => std::future::pending().await,
            }
        };
        let per_second = core.ticks_per_second();
        let tick_due = if opts.lockstep && core.has_control() {
            (per_second.is_some() && core.input_waiting()).then(tokio::time::Instant::now)
        } else {
            pacer.due(per_second, opts.fast_clock)
        };
        let tick = async {
            match tick_due {
                Some(d) => tokio::time::sleep_until(d).await,
                None => std::future::pending().await,
            }
        };
        let queue: Vec<Input> = tokio::select! {
            accepted = listeners.control.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                let id = next_conn;
                next_conn += 1;
                let (tx, rx) = mpsc::channel(OUT_QUEUE);
                router.control.insert(id, tx);
                tokio::spawn(control_conn(id, stream, events_tx.clone(), rx));
                continue;
            }
            accepted = listeners.topics.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                let id = next_conn;
                next_conn += 1;
                let (tx, rx) = mpsc::channel(OUT_QUEUE);
                router.topics.insert(id, tx);
                tokio::spawn(topic_conn(id, stream, opts.clone(), events_tx.clone(), rx));
                continue;
            }
            accepted = accept_if(&listeners.debug) => {
                let Ok((stream, _)) = accepted else { continue };
                let id = next_conn;
                next_conn += 1;
                let (tx, rx) = mpsc::channel(OUT_QUEUE);
                router.debug.insert(id, tx);
                tokio::spawn(debug_conn(id, stream, events_tx.clone(), rx));
                continue;
            }
            // Inputs only if answering made a debug peer's queue overflow.
            _ = relay_timeout => relays.expire(&mut router, tokio::time::Instant::now()),
            _ = tick => {
                if let Some(due) = tick_due {
                    pacer.fired(due, per_second);
                }
                vec![Input::Tick]
            }
            event = events.recv() => match event {
                Some(Event::Input(input)) => vec![input],
                Some(Event::Stop(reason)) => break reason,
                None => break "event channel closed".to_string(),
            },
            received = listeners.realtime.recv_from(&mut datagram) => {
                let Ok((n, from)) = received else { continue };
                match accept_datagram(&datagram[..n.min(datagram.len())], realtime_key.map(|(_, k)| k)) {
                    Some(packet) => {
                        // Snapshots go where the last good datagram came from.
                        realtime_peer = Some(from);
                        vec![Input::Realtime(packet)]
                    }
                    None => continue,
                }
            }
            _ = linger => break "the KSP client did not come back".to_string(),
        };

        let mut queue = queue;
        let mut goodbye = false;
        while let Some(input) = queue.pop() {
            let input = match input {
                Input::Debug(id, req)
                    if relays.welcomed.contains(&id)
                        && matches!(req.kind, Some(dp::debug_request::Kind::Eval(_)) | Some(dp::debug_request::Kind::Screenshot(_))) =>
                {
                    queue.extend(relays.relay(&mut router, log_conn, id, req));
                    continue;
                }
                Input::Control(id, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::DevEvalResult(r)) }) if log_conn == Some(id) => {
                    let kind = match r.outcome {
                        Some(cp::dev_eval_result::Outcome::Json(json)) => dp::debug_response::Kind::Json(json),
                        Some(cp::dev_eval_result::Outcome::Error(e)) => dp::debug_response::Kind::Error(e),
                        None => dp::debug_response::Kind::Error("KSP answered with neither a value nor an error".into()),
                    };
                    queue.extend(relays.answered(&mut router, r.id, kind));
                    continue;
                }
                Input::Control(id, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::DevScreenshotResult(r)) }) if log_conn == Some(id) => {
                    let kind = match r.outcome {
                        Some(cp::dev_screenshot_result::Outcome::Png(png)) => dp::debug_response::Kind::Png(png),
                        Some(cp::dev_screenshot_result::Outcome::Error(e)) => dp::debug_response::Kind::Error(e),
                        None => dp::debug_response::Kind::Error("KSP answered with neither a picture nor an error".into()),
                    };
                    queue.extend(relays.answered(&mut router, r.id, kind));
                    continue;
                }
                Input::Control(id, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::KspLog(batch)) }) => {
                    if log_conn == Some(id) {
                        ksp_log.write(batch);
                    } else if let Some(tx) = router.control.remove(&id) {
                        // As the core treats any other message before Hello.
                        // Its task reports ControlClosed once it has gone.
                        log::warn!(target: "control", "connection {id} sent KSP's log before it was welcomed; closing it");
                        let _ = tx.try_send(Out::Close);
                    }
                    continue;
                }
                // The welcomed KSP's mesh report: its file references
                // resolved to triangles where the files can be read.
                Input::Control(id, mut msg) if log_conn == Some(id) => {
                    if let Some(cp::client_to_server::Kind::Command(cp::Command {
                        op: Some(cp::command::Op::ReportPartGeometry(report)),
                        ..
                    })) = &mut msg.kind
                    {
                        resolve_report(&mut meshes, report);
                    }
                    Input::Control(id, msg)
                }
                other => other,
            };
            match &input {
                Input::ControlClosed(id) => {
                    router.control.remove(id);
                    if log_conn == Some(*id) {
                        log_conn = None;
                        queue.extend(relays.abandon(&mut router));
                    }
                    if realtime_key.is_some_and(|(c, _)| c == *id) {
                        realtime_key = None;
                        realtime_peer = None;
                    }
                }
                Input::TopicClosed(id) => {
                    router.topics.remove(id);
                }
                Input::DebugClosed(id) => {
                    router.debug.remove(id);
                    relays.welcomed.remove(id);
                }
                _ => {}
            }
            let now = start.elapsed().as_secs_f64();
            let recorded = recorder.is_some().then(|| input.clone());
            let mut out = core.handle(now, input);
            if let (Some(r), Some(input)) = (recorder.as_mut(), recorded) {
                if r.after(now, &input, &mut out) {
                    if let Some(path) = r.sink.current() {
                        core.set_journal_file(&path.display().to_string());
                    }
                }
            }
            // Scenery KSP sent that the server did not have: into the cache
            // (architecture §5.10), outside the core.
            for r in std::mem::take(&mut out.scenery) {
                match crate::scenery_cache::write(&opts.data_dir, &r) {
                    Ok(()) => log::info!(target: "ground", "the scenery of {} ({} triangles) is cached", r.site, r.triangles.len() / 3),
                    Err(e) => log::warn!(target: "ground", "the scenery of {} could not be cached: {e}", r.site),
                }
            }
            for (conn, msg) in &out.control {
                if let Some(cp::server_to_client::Kind::Welcome(w)) = &msg.kind {
                    log_conn = Some(*conn);
                    ksp_log.start();
                    realtime_key = Some((*conn, w.session_key));
                    realtime_peer = None;
                }
            }
            for snapshot in std::mem::take(&mut out.realtime) {
                if let Some(peer) = realtime_peer {
                    // Nothing on this channel needs to arrive: a datagram
                    // the socket cannot take now is dropped.
                    let _ = listeners.realtime.try_send_to(&snapshot.encode_to_vec(), peer);
                }
            }
            for (conn, msg) in &out.debug {
                if matches!(msg.kind, Some(dp::debug_response::Kind::Welcome(_))) {
                    relays.welcomed.insert(*conn);
                }
            }
            for conn in &out.close_debug {
                relays.welcomed.remove(conn);
            }
            goodbye |= out.goodbye;
            queue.extend(router.route(out));
        }

        if !opts.dev {
            if goodbye {
                break "the KSP client said goodbye".to_string();
            }
            if core.has_control() {
                had_control = true;
                deadline = None;
            } else if had_control && deadline.is_none() {
                log::info!(target: "server", "waiting {:?} for the KSP client to reconnect", opts.linger);
                deadline = Some(tokio::time::Instant::now() + opts.linger);
            }
        }
    };

    // Persist the world before exiting (no-op if no game was entered).
    core.save_persistent();

    // Clean shutdown: close every connection and let the writers finish.
    for (_, tx) in router.control.drain().chain(router.topics.drain()).chain(router.debug.drain()) {
        let _ = tx.try_send(Out::Close);
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    ksp_log.finish();
    reason
}

#[cfg(test)]
mod tests {
    use super::origin_allowed;

    #[test]
    fn origin_policy() {
        let extra = vec!["dragonglass://hud".to_string()];
        // Not a browser.
        assert!(origin_allowed(None, false, &[]));
        // Pages served from this machine.
        for o in ["http://localhost:5173", "http://127.0.0.1", "https://localhost", "http://[::1]:8080"] {
            assert!(origin_allowed(Some(o), false, &[]), "{o}");
        }
        // Anything else, including look-alikes.
        for o in [
            "https://example.com",
            "http://localhost.example.com",
            "http://127.0.0.1.example.com:80",
            "http://[::1].example.com",
            "null",
            "file://",
            "",
            "dragonglass://hud",
        ] {
            assert!(!origin_allowed(Some(o), false, &[]), "{o}");
        }
        assert!(origin_allowed(Some("dragonglass://hud"), false, &extra));
        assert!(origin_allowed(Some("https://example.com"), true, &[]));
    }

    #[test]
    fn the_pacer_takes_any_rate_without_a_panic() {
        use super::Pacer;
        use std::time::Duration;
        // A rate whose period is no Duration, or no Instant, does not tick.
        for per_second in [5.0e-299, 1.0e-300, f64::MIN_POSITIVE, 1.0e-18, 1.0e-12, 0.0, -1.0, f64::NAN, f64::INFINITY] {
            let mut pacer = Pacer { next: None };
            if let Some(due) = pacer.due(Some(per_second), false) {
                pacer.fired(due, Some(per_second));
            }
            pacer.fired(tokio::time::Instant::now(), Some(per_second));
        }
        assert!(Pacer { next: None }.due(Some(1.0e-300), false).is_none(), "a period of 1e300 s is no clock");
        // An ordinary rate ticks one period from now; fast, at once.
        let mut pacer = Pacer { next: None };
        let now = tokio::time::Instant::now();
        let due = pacer.due(Some(50.0), false).unwrap();
        assert!(due > now && due <= tokio::time::Instant::now() + Duration::from_millis(20));
        assert!(Pacer { next: None }.due(Some(50.0), true).unwrap() <= tokio::time::Instant::now());
        assert!(Pacer { next: None }.due(None, false).is_none());
    }
}
