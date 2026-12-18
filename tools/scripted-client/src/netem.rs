//! A UDP proxy between the client and the server's real-time port that
//! delays, jitters and drops datagrams, as a network would (the viewer
//! spike's `vspike-netem`): for tests of the playout and the prediction.
//!
//! Each datagram either way is held for half the round trip plus a
//! half-normal jitter, and lost with a given chance; the random numbers
//! come from a seed, so a run can be repeated. What the server sends is
//! also handed, undelayed, to a sink (the truth for a recording).

use std::collections::BinaryHeap;
use std::net::{SocketAddr, UdpSocket};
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
        let front = UdpSocket::bind((server.ip(), 0))?;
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
