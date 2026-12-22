//! A network between the client and the server, for tests: a UDP proxy to
//! the server's real-time port that delays, jitters and drops datagrams (the
//! viewer spike's `vspike-netem`), and a [`Link`] that carries the control
//! channel (TCP) too, for a KSP to play through.
//!
//! Each datagram either way is held for half the round trip plus a
//! half-normal jitter, and lost with a given chance; the random numbers
//! come from a seed, so a run can be repeated. What the server sends is
//! also handed, undelayed, to a sink (the truth for a recording).

use std::collections::BinaryHeap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct Profile {
    /// Round trip, seconds.
    pub rtt: f64,
    /// The half-normal jitter's scale each way, seconds.
    pub jitter: f64,
    /// The chance a datagram is lost, each way.
    pub loss: f64,
    pub seed: u64,
}

struct Held {
    due: Instant,
    seq: u64,
    to_client: bool,
    bytes: Vec<u8>,
}

impl PartialEq for Held {
    fn eq(&self, o: &Self) -> bool {
        (self.due, self.seq) == (o.due, o.seq)
    }
}
impl Eq for Held {}
impl PartialOrd for Held {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Held {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        (o.due, o.seq).cmp(&(self.due, self.seq))
    }
}

/// A running proxy; it stops when dropped.
pub struct Proxy {
    /// Where the client sends.
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A small, seeded generator (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// |N(0, 1)|, by Box–Muller.
    fn half_normal(&mut self) -> f64 {
        let (u, v) = (self.next().max(1e-12), self.next());
        ((-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()).abs()
    }
}

impl Proxy {
    /// Relay between a client and `server` with `profile`; each datagram
    /// the server sends is given to `truth`, with when it was taken, as it
    /// leaves the server.
    pub fn start(server: SocketAddr, profile: Profile, truth: Option<mpsc::Sender<(Instant, Vec<u8>)>>) -> std::io::Result<Proxy> {
        Self::start_at(SocketAddr::new(server.ip(), 0), server, profile, truth)
    }

    /// [`Proxy::start`], the client's side bound to `front`.
    pub fn start_at(front: SocketAddr, server: SocketAddr, profile: Profile, truth: Option<mpsc::Sender<(Instant, Vec<u8>)>>) -> std::io::Result<Proxy> {
        let front = UdpSocket::bind(front)?;
        let back = UdpSocket::bind((server.ip(), 0))?;
        front.set_nonblocking(true)?;
        back.set_nonblocking(true)?;
        let addr = front.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        std::thread::spawn(move || {
            let mut rng = Rng(profile.seed.max(1));
            let mut held = BinaryHeap::new();
            let mut client: Option<SocketAddr> = None;
            let mut buf = vec![0u8; 65_536];
            let mut seq = 0u64;
            while !done.load(Ordering::Relaxed) {
                let mut idle = true;
                let mut hold = |bytes: Vec<u8>, to_client: bool, rng: &mut Rng, held: &mut BinaryHeap<Held>| {
                    if rng.next() < profile.loss {
                        return;
                    }
                    let delay = profile.rtt / 2.0 + profile.jitter * rng.half_normal();
                    seq += 1;
                    held.push(Held { due: Instant::now() + Duration::from_secs_f64(delay), seq, to_client, bytes });
                };
                while let Ok((n, from)) = front.recv_from(&mut buf) {
                    client = Some(from);
                    hold(buf[..n].to_vec(), false, &mut rng, &mut held);
                    idle = false;
                }
                while let Ok((n, _)) = back.recv_from(&mut buf) {
                    if let Some(t) = &truth {
                        let _ = t.send((Instant::now(), buf[..n].to_vec()));
                    }
                    hold(buf[..n].to_vec(), true, &mut rng, &mut held);
                    idle = false;
                }
                while held.peek().is_some_and(|h| h.due <= Instant::now()) {
                    let h = held.pop().unwrap();
                    if h.to_client {
                        if let Some(c) = client {
                            let _ = front.send_to(&h.bytes, c);
                        }
                    } else {
                        let _ = back.send_to(&h.bytes, server);
                    }
                    idle = false;
                }
                if idle {
                    std::thread::sleep(Duration::from_micros(200));
                }
            }
        });
        Ok(Proxy { addr, stop })
    }
}

/// Both channels between a KSP and a server on this machine, delayed: the
/// control channel (TCP) by half the round trip each way, in order, and the
/// real-time channel (UDP) as [`Proxy`] has it. It listens on
/// [`Link::ADDRESS`], another loopback address than the server's, at the
/// server's own two ports: a client takes the real-time channel to be on the
/// control channel's host at the port the Welcome gives, so nothing on the
/// way is rewritten. The topic and debug channels are not carried. A TCP
/// packet is never lost: what a loss costs the control channel (a
/// retransmission) is not modelled. It stops when dropped; what is
/// connected then goes on until either side closes it.
pub struct Link {
    /// Where the client connects.
    pub control: SocketAddr,
    stop: Arc<AtomicBool>,
    _realtime: Proxy,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Link {
    /// Linux answers on all of 127.0.0.0/8.
    pub const ADDRESS: IpAddr = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));

    pub fn start(control: SocketAddr, realtime: SocketAddr, profile: Profile) -> std::io::Result<Link> {
        let listener = TcpListener::bind((Self::ADDRESS, control.port()))?;
        listener.set_nonblocking(true)?;
        let at = listener.local_addr()?;
        let proxy = Proxy::start_at(SocketAddr::new(Self::ADDRESS, realtime.port()), realtime, profile, None)?;
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let delay = Duration::from_secs_f64(profile.rtt / 2.0);
        std::thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                let Ok((client, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                // No server: the client's connection closes.
                let _ = client.set_nonblocking(false).and_then(|()| carry(client, control, delay));
            }
        });
        Ok(Link { control: at, stop, _realtime: proxy })
    }
}

/// Join `client` to the server at `to`, every byte `delay` late.
fn carry(client: TcpStream, to: SocketAddr, delay: Duration) -> std::io::Result<()> {
    let server = TcpStream::connect(to)?;
    client.set_nodelay(true)?;
    server.set_nodelay(true)?;
    for (from, to) in [(client.try_clone()?, server.try_clone()?), (server, client)] {
        one_way(from, to, delay);
    }
    Ok(())
}

fn one_way(mut from: TcpStream, mut to: TcpStream, delay: Duration) {
    // What is on the way is bounded, as a connection's window bounds it.
    let (way, arrivals) = mpsc::sync_channel::<(Instant, Vec<u8>)>(4096);
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 65_536];
        while let Ok(n) = from.read(&mut buf) {
            // An empty packet is the end of the stream, as late as the rest.
            if way.send((Instant::now() + delay, buf[..n].to_vec())).is_err() || n == 0 {
                break;
            }
        }
    });
    std::thread::spawn(move || {
        for (due, bytes) in arrivals {
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            if bytes.is_empty() || to.write_all(&bytes).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Both);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both channels take the round trip and keep what they carry whole,
    /// on the server's own ports.
    #[test]
    fn a_link_delays_both_channels() {
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let (control, realtime) = (tcp.local_addr().unwrap(), udp.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut s, _) = tcp.accept().unwrap();
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = s.read(&mut buf) {
                s.write_all(&buf[..n]).unwrap();
            }
        });
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok((n, from)) = udp.recv_from(&mut buf) {
                udp.send_to(&buf[..n], from).unwrap();
            }
        });
        let rtt = Duration::from_millis(80);
        let link = Link::start(control, realtime, Profile { rtt: rtt.as_secs_f64(), jitter: 0.0, loss: 0.0, seed: 1 }).unwrap();
        assert_eq!(link.control, SocketAddr::new(Link::ADDRESS, control.port()));

        let mut client = TcpStream::connect(link.control).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let sent: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let began = Instant::now();
        let mut out = client.try_clone().unwrap();
        let data = sent.clone();
        std::thread::spawn(move || out.write_all(&data).unwrap());
        let mut first = [0u8; 1];
        client.read_exact(&mut first).unwrap();
        assert!(began.elapsed() >= rtt, "the control channel's answer came in {:?}", began.elapsed());
        let mut rest = vec![0u8; sent.len() - 1];
        client.read_exact(&mut rest).unwrap();
        assert!(first[0] == sent[0] && rest == sent[1..], "the control channel's bytes in order");

        let datagram = UdpSocket::bind("127.0.0.1:0").unwrap();
        datagram.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let began = Instant::now();
        datagram.send_to(b"tick", SocketAddr::new(Link::ADDRESS, realtime.port())).unwrap();
        let mut buf = [0u8; 16];
        let (n, _) = datagram.recv_from(&mut buf).unwrap();
        assert!(&buf[..n] == b"tick" && began.elapsed() >= rtt, "the real-time channel's answer came in {:?}", began.elapsed());
    }
}
