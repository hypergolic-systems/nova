//! The demonstration flight the binary plays, on a loop, so the UI has a
//! live world to show without KSP: launch, first-stage burn to burn-out,
//! staging, an upper-stage burn, a coast, then a revert to launch.

use std::time::{Duration, Instant};

use anyhow::Result;
use nova_proto::control as cp;

use crate::client::ScriptedClient;

/// Paces a client against the wall clock: `speed` seconds of UT per second.
pub struct Pacer {
    speed: f64,
    wall0: Instant,
    ut0: f64,
}

impl Pacer {
    /// `speed <= 0` means as fast as possible.
    pub fn new(client: &ScriptedClient, speed: f64) -> Self {
        Pacer { speed, wall0: Instant::now(), ut0: client.ut }
    }

    /// Call after UT has jumped (a revert), so the pace restarts from here.
    pub fn rebase(&mut self, client: &ScriptedClient) {
        self.wall0 = Instant::now();
        self.ut0 = client.ut;
    }

    pub fn step(&self, client: &mut ScriptedClient) -> Result<()> {
        client.step()?;
        if self.speed > 0.0 {
            let due = self.wall0 + Duration::from_secs_f64((client.ut - self.ut0) / self.speed);
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
        }
        Ok(())
    }

    pub fn run_for(&self, client: &mut ScriptedClient, seconds: f64) -> Result<()> {
        let until = client.ut + seconds;
        while client.ut < until - crate::client::DT / 2.0 {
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
pub fn fly(c: &mut ScriptedClient, pacer: &Pacer, upper_burn: f64, coast: f64) -> Result<()> {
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

/// Play the flight `passes` times (0: for ever), reverting to launch between
/// passes.
pub fn demo(c: &mut ScriptedClient, speed: f64, passes: u32, upper_burn: f64, coast: f64) -> Result<()> {
    c.warp_rate = if speed > 0.0 { speed } else { 1.0 };
    c.new_game()?;
    c.launch("two-stage")?;
    let mut pacer = Pacer::new(c, speed);
    let mut pass = 0;
    loop {
        fly(c, &pacer, upper_burn, coast)?;
        pass += 1;
        if passes != 0 && pass >= passes {
            return Ok(());
        }
        c.command_ok(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}))?;
        pacer.rebase(c);
    }
}
