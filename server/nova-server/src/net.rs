//! IO at the edge: the two listeners, one task per connection, and the single
//! loop that feeds [`Core`]. Nothing here knows what the messages mean.
//!
//! A connection is a reader task and a writer task joined to the core loop by
//! channels. The channel to a connection's writer is bounded: a peer that
//! stops reading is disconnected when it fills, so it cannot make the server
//! hold unbounded memory or stall anyone else.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use nova_proto::{control as cp, framing, topics as tp};
use prost::Message as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;

use crate::core::{Core, Input, Output};
use crate::ksp_log::KspLogFile;
use crate::topics::ConnId;

/// Path of the topic channel on the topics listener.
pub const TOPICS_PATH: &str = "/topics";
/// Messages queued for one connection before it is considered stuck.
const OUT_QUEUE: usize = 1024;
/// A topic client pings every 5 s; one silent for this long is gone.
const TOPIC_IDLE: Duration = Duration::from_secs(30);
/// Largest topic-channel message accepted from a client.
const TOPIC_MAX_MESSAGE: usize = 1 << 20;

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
}

pub struct Listeners {
    pub control: TcpListener,
    pub topics: TcpListener,
}

impl Listeners {
    /// Bind both listeners on the one address `ip`, never on every
    /// interface. Port 0 picks a free one.
    pub async fn bind(ip: std::net::IpAddr, control_port: u16, topics_port: u16) -> std::io::Result<Self> {
        Ok(Listeners {
            control: TcpListener::bind(SocketAddr::from((ip, control_port))).await?,
            topics: TcpListener::bind(SocketAddr::from((ip, topics_port))).await?,
        })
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
            match cp::ClientToServer::decode(body.as_slice()) {
                Ok(msg) => {
                    if reader_events.send(Event::Input(Input::Control(id, msg))).await.is_err() {
                        break;
                    }
                }
                Err(e) => {
                    log::warn!(target: "control", "connection {id}: undecodable message: {e}");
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
        follow_up
    }
}

/// Serve until told to stop. Returns the reason.
pub async fn run(mut core: Core, listeners: Listeners, opts: Options, start: Instant) -> String {
    let (events_tx, mut events) = mpsc::channel::<Event>(4096);
    let mut router = Router { control: HashMap::new(), topics: HashMap::new() };
    let mut next_conn: ConnId = 1;
    // KSP's log (`KspLog`) never reaches the core: it is written here, for
    // the connection the core last welcomed, and the file starts again with
    // each Welcome.
    let mut ksp_log = KspLogFile::new(&opts.data_dir);
    let mut log_conn: Option<ConnId> = None;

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

    let mut had_control = false;
    let mut deadline: Option<tokio::time::Instant> = None;
    let reason = loop {
        let linger = async {
            match deadline {
                Some(d) => tokio::time::sleep_until(d).await,
                None => std::future::pending().await,
            }
        };
        let input = tokio::select! {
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
            event = events.recv() => match event {
                Some(Event::Input(input)) => input,
                Some(Event::Stop(reason)) => break reason,
                None => break "event channel closed".to_string(),
            },
            _ = linger => break "the KSP client did not come back".to_string(),
        };

        let mut queue = vec![input];
        let mut goodbye = false;
        while let Some(input) = queue.pop() {
            let input = match input {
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
                other => other,
            };
            match &input {
                Input::ControlClosed(id) => {
                    router.control.remove(id);
                    if log_conn == Some(*id) {
                        log_conn = None;
                    }
                }
                Input::TopicClosed(id) => {
                    router.topics.remove(id);
                }
                _ => {}
            }
            let out = core.handle(start.elapsed().as_secs_f64(), input);
            for (conn, msg) in &out.control {
                if matches!(msg.kind, Some(cp::server_to_client::Kind::Welcome(_))) {
                    log_conn = Some(*conn);
                    ksp_log.start();
                }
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

    // Clean shutdown: close every connection and let the writers finish.
    for (_, tx) in router.control.drain().chain(router.topics.drain()) {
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
}
