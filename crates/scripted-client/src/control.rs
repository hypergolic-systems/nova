//! The control channel's client side: a blocking TCP connection carrying
//! length-prefixed protobuf (`proto/nova_control.proto`).

use std::io::Write;
use std::net::TcpStream;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use nova_proto::control::{client_to_server, server_to_client, ClientToServer, Hello, Reject, ServerToClient, Welcome};
use nova_proto::framing;

pub struct Connection {
    stream: TcpStream,
}

impl Connection {
    /// Open the socket without saying Hello.
    pub fn open(addr: &str) -> Result<Self> {
        let stream = TcpStream::connect(addr).with_context(|| format!("connecting to {addr}"))?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        Ok(Connection { stream })
    }

    /// Open the socket and complete the handshake.
    pub fn connect(addr: &str, token: &str, build: &str) -> Result<(Self, Welcome)> {
        let mut conn = Self::open(addr)?;
        match conn.hello(nova_proto::control::PROTOCOL, token, build)? {
            Ok(welcome) => Ok((conn, welcome)),
            Err(reject) => bail!("nova-server rejected the connection: {}", reject.message),
        }
    }

    pub fn hello(&mut self, protocol: u32, token: &str, build: &str) -> Result<std::result::Result<Welcome, Reject>> {
        self.send(client_to_server::Kind::Hello(Hello {
            protocol,
            build: build.to_string(),
            client: "nova-scripted-client".into(),
            token: token.to_string(),
        }))?;
        match self.recv()?.kind {
            Some(server_to_client::Kind::Welcome(w)) => Ok(Ok(w)),
            Some(server_to_client::Kind::Reject(r)) => Ok(Err(r)),
            other => bail!("expected Welcome or Reject, got {other:?}"),
        }
    }

    pub fn send(&mut self, kind: client_to_server::Kind) -> Result<()> {
        framing::write(&mut self.stream, &ClientToServer { kind: Some(kind) }).context("sending to nova-server")
    }

    /// Bytes that are not a protocol message at all, for robustness tests.
    pub fn send_raw(&mut self, bytes: &[u8]) -> Result<()> {
        self.stream.write_all(bytes).context("sending to nova-server")
    }

    pub fn recv(&mut self) -> Result<ServerToClient> {
        framing::read(&mut self.stream)
            .context("reading from nova-server")?
            .ok_or_else(|| anyhow!("nova-server closed the control connection"))
    }

    /// `Ok(None)` when the server closed the connection.
    pub fn recv_or_eof(&mut self) -> Result<Option<ServerToClient>> {
        match framing::read(&mut self.stream) {
            Ok(m) => Ok(m),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset) => Ok(None),
            Err(e) => Err(e).context("reading from nova-server"),
        }
    }
}
