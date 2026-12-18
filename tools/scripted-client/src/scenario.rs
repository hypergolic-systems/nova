//! The demonstration flight the binary plays, on a loop, so the UI has a
//! live world to show without KSP: launch, first-stage burn to burn-out,
//! staging, an upper-stage burn, a coast, then a revert to launch.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use nova_proto::control as cp;

use crate::client::{ScriptedClient, DT};

/// What a person can ask of the running demonstration, standing in for the
/// pause key and the warp keys.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Remote {
    Pause,
    Resume,
    /// Physics warp: this many times the base pace.
    Warp(u32),
}

/// The largest warp accepted.
pub const MAX_WARP: u32 = 1000;

impl Remote {
    /// One line: `pause`, `resume` or `warp <n>`.
    pub fn parse(line: &str) -> Result<Remote, String> {
        let mut words = line.split_whitespace();
        let remote = match (words.next(), words.next()) {
            (Some("pause"), None) => Remote::Pause,
            (Some("resume"), None) => Remote::Resume,
            (Some("warp"), Some(n)) => match n.parse::<u32>() {
                Ok(n) if (1..=MAX_WARP).contains(&n) => Remote::Warp(n),
                _ => return Err(format!("warp takes a whole number from 1 to {MAX_WARP}")),
            },
            _ => return Err("commands: pause | resume | warp <n>".into()),
        };
        match words.next() {
            None => Ok(remote),
            Some(_) => Err("commands: pause | resume | warp <n>".into()),
        }
    }

    /// Listen on `addr` (loopback) for line commands, one or more per
    /// connection, each answered `ok` or `error: ...`:
    ///
    /// ```text
    /// echo "warp 10" | nc 127.0.0.1 47602
    /// ```
    ///
    /// Returns the address bound (useful with port 0) and the commands.
    pub fn listen(addr: &str) -> Result<(std::net::SocketAddr, mpsc::Receiver<Remote>)> {
        let listener = TcpListener::bind(addr).with_context(|| format!("listening for commands on {addr}"))?;
        let bound = listener.local_addr()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let Ok(mut reply) = stream.try_clone() else { continue };
                for line in BufReader::new(stream).lines().map_while(|l| l.ok()) {
                    let answer = match Remote::parse(&line) {
                        Ok(remote) => {
                            if tx.send(remote).is_err() {
                                return;
                            }
                            "ok\n".to_string()
                        }
                        Err(e) => format!("error: {e}\n"),
                    };
                    if reply.write_all(answer.as_bytes()).is_err() {
                        break;
                    }
                }
            }
        });
        Ok((bound, rx))
    }
}

/// Paces a client and applies [`Remote`] commands between frames.
///
/// Against a server that runs its own clock (wall time), pause and warp are
/// the server's commands (`SetPaused`, `SetWarp`), and a frame is the
/// client's 20 ms. Against `nova-server --lockstep` the client moves the
/// clock, and the pacer holds it to `speed` seconds of UT per second times
/// the warp asked for (0: as fast as the server goes).
pub struct Pacer {
    speed: f64,
    /// The warp asked for: the pace's multiple in lockstep.
    warp: f64,
    wall0: Instant,
    ut0: f64,
    remote: Option<mpsc::Receiver<Remote>>,
}

impl Pacer {
    /// `speed <= 0` means as fast as possible (lockstep only).
    pub fn new(client: &ScriptedClient, speed: f64) -> Self {
        Pacer { speed, warp: 1.0, wall0: Instant::now(), ut0: client.ut, remote: None }
    }

    pub fn with_remote(mut self, remote: mpsc::Receiver<Remote>) -> Self {
        self.remote = Some(remote);
        self
    }

    /// Call after UT has jumped (a revert) or the pace has changed, so the
    /// pace restarts from here.
    pub fn rebase(&mut self, client: &ScriptedClient) {
        self.wall0 = Instant::now();
        self.ut0 = client.ut;
    }

    /// Apply one command, as the pause and warp keys would.
    pub fn apply(&mut self, client: &mut ScriptedClient, remote: Remote) -> Result<()> {
        match remote {
            Remote::Pause => drop(client.set_paused(true)?),
            Remote::Resume => drop(client.set_paused(false)?),
            Remote::Warp(n) if client.lockstep => self.warp = n.clamp(1, MAX_WARP) as f64,
            Remote::Warp(n) => drop(client.set_warp(n.clamp(1, MAX_WARP) as f64)?),
        }
        self.rebase(client);
        Ok(())
    }

    pub fn step(&mut self, client: &mut ScriptedClient) -> Result<()> {
        let pending: Vec<Remote> = self.remote.iter().flat_map(|rx| rx.try_iter()).collect();
        for remote in pending {
            self.apply(client, remote)?;
        }
        client.step()?;
        if client.lockstep && self.speed > 0.0 {
            let due = if client.paused {
                // UT is not moving: frames go out at the frame rate.
                Instant::now() + Duration::from_secs_f64(DT)
            } else {
                self.wall0 + Duration::from_secs_f64((client.ut - self.ut0) / (self.speed * self.warp))
            };
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
        }
        Ok(())
    }

    pub fn run_for(&mut self, client: &mut ScriptedClient, seconds: f64) -> Result<()> {
        let until = client.ut + seconds;
        while client.ut < until - DT / 2.0 {
            self.step(client)?;
        }
        Ok(())
    }
}

fn active_thrust(c: &ScriptedClient) -> f64 {
    c.active().map_or(0.0, |v| c.thrust(v))
}

/// One pass of the flight, starting from a freshly launched (or reverted)
/// vessel on the pad. `upper_burn` and `coast` are seconds of UT.
pub fn fly(c: &mut ScriptedClient, pacer: &mut Pacer, upper_burn: f64, coast: f64) -> Result<()> {
    pacer.run_for(c, 3.0)?;
    c.throttle = 1.0;
    c.stage()?; // booster ignition
    pacer.step(c)?;
    while active_thrust(c) > 0.0 {
        pacer.step(c)?;
    }
    pacer.run_for(c, 2.0)?;
    c.stage()?; // decouple
    pacer.run_for(c, 2.0)?;
    c.stage()?; // upper-stage ignition
    pacer.run_for(c, upper_burn)?;
    c.throttle = 0.0;
    pacer.run_for(c, coast)?;
    Ok(())
}

/// DEVELOPMENT ONLY: `count` satellites straight into assorted orbits about
/// Kerbin, and one about the Mun, by the server's placement command.
pub fn place_fleet(c: &mut ScriptedClient, count: u32) -> Result<()> {
    for i in 0..count {
        let k = i as f64;
        let orbit = cp::Orbit {
            body: 1,
            semi_major_axis: 700_000.0 + 150_000.0 * k,
            eccentricity: 0.02 * (k % 5.0),
            inclination: 0.15 * (k % 7.0),
            lan: 0.7 * k,
            argument_of_periapsis: 0.3 * k,
            mean_anomaly_at_epoch: 1.1 * k,
            epoch: 0.0,
        };
        c.place_in_orbit("power-sat", &format!("Relay {}", i + 1), orbit, false)?;
    }
    if count > 0 {
        let orbit = cp::Orbit { body: 2, semi_major_axis: 260_000.0, ..Default::default() };
        c.place_in_orbit("probe", "Mun Scout", orbit, false)?;
    }
    Ok(())
}

/// Play the flight `passes` times (0: for ever), reverting to launch between
/// passes. `remote` lets someone pause and warp it while it plays.
pub fn demo(
    c: &mut ScriptedClient,
    speed: f64,
    passes: u32,
    upper_burn: f64,
    coast: f64,
    remote: Option<mpsc::Receiver<Remote>>,
    fleet: u32,
) -> Result<()> {
    c.new_game()?;
    if !c.lockstep && speed > 0.0 && speed != 1.0 {
        // The server's clock: physics warp at most, so that the flight is
        // flown and not put on rails.
        c.set_warp(speed.min(crate::viewer::MAX_PHYSICS_WARP))?;
    }
    place_fleet(c, fleet)?;
    c.launch("two-stage-finned")?;
    let mut pacer = Pacer::new(c, speed);
    if let Some(remote) = remote {
        pacer = pacer.with_remote(remote);
    }
    let mut pass = 0;
    loop {
        fly(c, &mut pacer, upper_burn, coast)?;
        pass += 1;
        if passes != 0 && pass >= passes {
            return Ok(());
        }
        c.command_ok(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}))?;
        pacer.rebase(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_commands_parse_strictly() {
        assert_eq!(Remote::parse("pause"), Ok(Remote::Pause));
        assert_eq!(Remote::parse("  resume \r"), Ok(Remote::Resume));
        assert_eq!(Remote::parse("warp 10"), Ok(Remote::Warp(10)));
        for bad in ["", "warp", "warp 0", "warp 1001", "warp -3", "warp ten", "pause now", "warp 2 3", "stop"] {
            assert!(Remote::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn commands_sent_to_the_listener_are_answered_and_delivered_in_order() {
        use std::io::Read;
        let (addr, rx) = Remote::listen("127.0.0.1:0").unwrap();
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        stream.write_all(b"warp 4\nnonsense\npause\n").unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answers = String::new();
        stream.read_to_string(&mut answers).unwrap();
        let lines: Vec<&str> = answers.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!((lines[0], lines[2]), ("ok", "ok"));
        assert!(lines[1].starts_with("error: "));
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), vec![Remote::Warp(4), Remote::Pause]);
    }
}
