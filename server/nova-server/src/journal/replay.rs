//! A journal fed again through a core restored from its header: the same
//! [`Core::handle`] with the same inputs (no replay-only path).

use super::pj;
use crate::core::{Config, Core, Output};

pub struct Replay {
    core: Core,
    /// The inputs not yet fed, the next last.
    inputs: Vec<pj::Input>,
    /// The server time of the input fed last.
    now: f64,
}

impl Replay {
    /// A replay of `records`: the first must be the header, every other an
    /// input. The core runs on `cfg` (a replay's own data directory:
    /// [`super::recorded_config`] gives the recorded one on another).
    pub fn open(records: Vec<pj::Record>, cfg: Config) -> Result<Replay, String> {
        let mut records = records.into_iter();
        let header = match records.next().and_then(|r| r.kind) {
            Some(pj::record::Kind::Header(h)) => h,
            _ => return Err("the journal does not start with a header".to_string()),
        };
        let mut inputs = Vec::new();
        for (i, r) in records.enumerate() {
            match r.kind {
                Some(pj::record::Kind::Input(input)) => inputs.push(input),
                _ => return Err(format!("record {} is not an input", i + 1)),
            }
        }
        // Checked now: a record that does not decode is no journal.
        for r in &inputs {
            super::input_from_proto(r)?;
        }
        inputs.reverse();
        let core = Core::restore(cfg, &header)?;
        Ok(Replay { core, inputs, now: 0.0 })
    }

    /// Feed the next input to the core, and what it answered; `None` at the
    /// journal's end.
    pub fn step(&mut self) -> Option<Output> {
        let record = self.inputs.pop()?;
        let (now, input) = super::input_from_proto(&record).ok()?;
        self.now = now;
        Some(self.core.handle(now, input))
    }

    pub fn core(&self) -> &Core {
        &self.core
    }

    pub fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    /// The server time of the input fed last (0 before the first): the time
    /// an input from outside the journal is given.
    pub fn now(&self) -> f64 {
        self.now
    }

    /// The inputs not yet fed.
    pub fn remaining(&self) -> usize {
        self.inputs.len()
    }
}
