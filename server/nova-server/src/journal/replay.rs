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
    /// [`super::recorded_config`] gives the recorded one on another), whose
    /// saves and craft files are emptied and given the header's files
    /// ([`prepare_data_dir`]): never give it a directory whose files matter.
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
        let (crafts, saves) = header.carried.as_ref().map_or((&[][..], &[][..]), |c| (&c.crafts[..], &c.saves[..]));
        prepare_data_dir(&cfg.data_dir, crafts, saves)?;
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

/// Make `dir` the data directory the journal began in, as far as the core
/// reads it after a load: of the saves (`saves/`: persistent, quicksave,
/// named saves) only those the header carried, which a save would find in
/// its way (a load's bytes are the header's, and what is read later was
/// written in the replay), and exactly the craft files the header carried,
/// each with its modification time (which the craft list shows). An earlier
/// replay into the same directory leaves nothing that changes this one.
pub fn prepare_data_dir(dir: &std::path::Path, crafts: &[pj::CraftFileCarried], saves: &[pj::SaveFileCarried]) -> Result<(), String> {
    for sub in ["saves", "crafts"] {
        let path = dir.join(sub);
        match std::fs::remove_dir_all(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot empty {}: {e}", path.display())),
        }
    }
    for s in saves {
        write_carried(&dir.join("saves"), &s.file, &s.bytes)?;
    }
    for c in crafts {
        let (path, file) = write_carried(&dir.join("crafts"), &c.file, &c.bytes)?;
        let modified = std::time::UNIX_EPOCH + std::time::Duration::from_nanos(u64::try_from(c.modified_unix_ns).unwrap_or(0));
        file.set_modified(modified).map_err(|e| format!("cannot date {}: {e}", path.display()))?;
    }
    Ok(())
}

/// Write a file a header carried into `dir`, by its name.
fn write_carried(dir: &std::path::Path, name: &str, bytes: &[u8]) -> Result<(std::path::PathBuf, std::fs::File), String> {
    // A name, never a path: nothing is written outside `dir`.
    let file_name = std::path::Path::new(name);
    if file_name.components().count() != 1 || !matches!(file_name.components().next(), Some(std::path::Component::Normal(_))) {
        return Err(format!("the file {name:?} carried is not a file name"));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let path = dir.join(file_name);
    let file = std::fs::File::create(&path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    std::io::Write::write_all(&mut &file, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok((path, file))
}
