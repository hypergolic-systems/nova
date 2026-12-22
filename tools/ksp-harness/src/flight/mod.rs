//! Flights: scenarios about the server's physics, which need no KSP. One is
//! written once, against [`Flight`], and flown on either backend: with no
//! KSP (the default), or with KSP connected (`--ksp`), which only observes.

use crate::scenario::{Ctx, Finished, Job, Report, Run};
use anyhow::{bail, Result};
use std::path::PathBuf;
use std::time::Instant;

/// How flights are flown when no KSP is asked for.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// The base install, whose models the server reads if it is there.
    pub base: PathBuf,
}

/// What a flight scenario gets to work with.
pub struct Flight<'a> {
    pub report: &'a mut Report,
}

/// Fly `job` with no KSP.
pub fn without_ksp(job: &Job, _settings: &Settings) -> Finished {
    let started = Instant::now();
    let mut report = Report::new(started, job.dir.clone());
    let result = match job.scenario.run {
        Run::Flight(run) => run(&mut Flight { report: &mut report }),
        Run::Ksp(_) => Err(anyhow::anyhow!("{} needs KSP", job.scenario.name)),
    };
    report.close(job.scenario, job.repeat, "no KSP", started.elapsed().as_secs_f64(), &result)
}

/// Fly a flight in the KSP of `ctx`.
pub fn in_ksp(_ctx: &mut Ctx, _run: fn(&mut Flight) -> Result<()>) -> Result<()> {
    bail!("not built")
}
