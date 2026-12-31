//! Flights: scenarios about the server's physics, which need no KSP. One is
//! written once, against [`Flight`], and flown over either [`Link`]: a real
//! `nova-server` in lockstep with the scripted client (the default), or KSP
//! (`--ksp`), which only observes. Flying, the journal, its replay and the
//! judging are the same over both.
//!
//! Nothing here steers: the pilot is `nova-autopilot`.

mod ksp;
pub mod landing;
mod lockstep;
pub mod mission;
pub mod probe;
pub mod surface;
pub mod touchdown;

use crate::scenario::{keep_server_files, Ctx, Finished, Job, Report, Run, Verdict};
use anyhow::{bail, Context, Result};
use nova_autopilot::{Autopilot, Body, Command, Inertia, Limits, Place, Program, Status, Vec3d, VesselState};
use nova_proto::{control as cp, realtime as rp};
use nova_scripted_client::autopilot::{standing_foot, vessel_state, Site};
use nova_scripted_client::client::DT;
use nova_scripted_client::kept::KeptGround;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};
use surface::{Level, Surface, Under};
use touchdown::Traced;

/// Which ground a flight without KSP is flown over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Over {
    /// Real ground if there is some kept, else the synthetic one.
    #[default]
    Any,
    /// Ground kept from an earlier KSP run (`ksp-harness keep-ground`).
    Kept,
    /// The scripted client's own.
    Synthetic,
}

/// How flights are flown.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// The base install, whose models the server reads if it is there.
    pub base: PathBuf,
    pub over: Over,
    /// What of a kept world to fly without, to see which of it matters.
    pub without: Vec<Kept>,
}

/// The parts of a kept world. Without one, the synthetic world's is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Kept {
    Quads,
    Scenery,
    Shapes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Helper {
    Sas,
    Rcs,
}

/// The two ways to fly: what a flight needs of whatever stands between it
/// and the server.
trait Link {
    /// What the result says of it: the ground flown over.
    fn ground(&self) -> String;
    /// A new game and `craft` on the launch pad, standing, SAS and RCS off.
    fn to_pad(&mut self, craft: &str) -> Result<u32>;
    /// The body and the launch site of the pad.
    fn home(&mut self) -> Result<(nova_sim::Body, Place)>;
    fn scenery(&mut self) -> Result<Vec<cp::Scenery>>;
    /// The terrain quad `key` of the home body; `None` where there is none
    /// to be had.
    fn quad(&mut self, key: &cp::QuadKey) -> Result<Option<cp::TerrainQuad>>;
    fn stage(&mut self) -> Result<()>;
    /// Switch SAS or RCS on or off.
    fn switch(&mut self, what: Helper, on: bool) -> Result<()>;
    /// Ask for the vessel's landing legs out or in, as the gear key does.
    fn legs(&mut self, out: bool) -> Result<()>;
    /// Its landing legs as they are now.
    fn legs_now(&mut self) -> Result<Vec<Leg>>;
    /// Put the vessel somewhere: for a probe, never in a flight that is
    /// judged.
    fn put(&mut self, m: cp::DevSetMotion) -> Result<()>;
    /// Whether SAS and RCS are on.
    fn helpers(&mut self) -> Result<(bool, bool)>;
    /// The parts of the vessel.
    fn parts(&mut self) -> Result<usize>;
    /// The newest snapshot, and how long after it a command given now acts, s.
    fn snapshot(&mut self) -> Result<(rp::Snapshot, f64)>;
    /// Give `command`, and let the clock run on to the next snapshot.
    fn give(&mut self, command: &Command) -> Result<()>;
    /// Where KSP reads the vessel's root back from where it drew it, less
    /// where the server has it: north, east, up, m. `None` with no KSP.
    fn drawn_off(&mut self) -> Result<Option<[f64; 3]>>;
    /// The flight is over: the server's data directory and its executable.
    fn files(&mut self) -> Result<(PathBuf, PathBuf)>;
}

/// A landing leg.
#[derive(Clone, Debug, Default)]
pub struct Leg {
    /// How far out its motor has it, 0..1, as the server says.
    pub out: f64,
    /// How KSP draws it.
    pub drawn: Option<DrawnLeg>,
}

#[derive(Clone, Debug, Default)]
pub struct DrawnLeg {
    pub out: f64,
    /// How far in its strut is, and its sole above the ground KSP draws, m.
    pub pressed: f64,
    pub gap: Option<f64>,
    /// How often each of its sounds has begun, and which loops now.
    pub sounds: Vec<(String, u64, bool)>,
}

/// What a flight scenario gets to work with.
pub struct Flight<'a> {
    pub report: &'a mut Report,
    link: Box<dyn Link + 'a>,
    vessel: u32,
    site: Option<Site>,
    surface: Option<Surface>,
    /// What the pad is read back off by at rest ([`Link::drawn_off`]).
    drawn_at_rest: Option<[f64; 3]>,
    /// Each later reading less that: when, and how far, m.
    drawn: Vec<(f64, f64)>,
    /// SAS is switched on the next time the vessel is lower than this, m.
    sas_below: Option<f64>,
    /// How long the throttle stays as it was after a landing, s.
    cut_after: f64,
    /// How long each exchange with the server took, s, and at what UT: with
    /// no KSP that is a tick, and what goes with it.
    took: Vec<(f64, f64)>,
}

/// A leg of a flight: its programs, and the ground it is flown over.
pub enum Below {
    /// The height of one place, m: across a step in the ground.
    Level(f64),
    /// Whatever is under the vessel.
    Real,
}

impl<'a> Flight<'a> {
    fn new(report: &'a mut Report, link: Box<dyn Link + 'a>) -> Flight<'a> {
        Flight { report, link, vessel: 0, site: None, surface: None, drawn_at_rest: None, drawn: Vec::new(), sas_below: None, cut_after: 0.0, took: Vec::new() }
    }

    fn site(&self) -> Result<Site> {
        self.site.context("no vessel is on the pad yet")
    }

    pub fn surface(&self) -> Result<&Surface> {
        self.surface.as_ref().context("no ground has been looked at yet")
    }

    pub fn body(&self) -> Result<Body> {
        Ok(self.site()?.body)
    }

    /// `craft` on the pad of a new game, standing still, with what is under
    /// and around it known. Returns the pad's place.
    pub fn to_pad(&mut self, craft: &str) -> Result<Place> {
        self.report.step(format!("{craft} to the pad"));
        self.vessel = self.link.to_pad(craft)?;
        self.report.metric("ground", self.link.ground());
        let (home, pad) = self.link.home()?;
        let mut surface = Surface::new(&home, pad)?;
        for s in self.link.scenery()? {
            surface.add_scenery(&s);
        }
        self.surface = Some(surface);
        self.learn(pad, 0.0)?;
        self.stand_still()
    }

    /// Wait until the vessel stands still, and take where it stands for what
    /// it stands on: also after its legs came out or in. Returns the place.
    fn stand_still(&mut self) -> Result<Place> {
        let body = self.site.map_or_else(|| self.link.home().map(|(home, _)| Body::of(&home)), |s| Ok(s.body))?;
        let mut last = None;
        let mut still = 0;
        for _ in 0..100 {
            let s = self.link.snapshot()?.0;
            let m = s.vessels.iter().find(|m| m.vessel == self.vessel).context("the server says nothing of the vessel")?;
            let p = m.position.as_ref().map(|p| Vec3d::new(p.x, p.y, p.z)).context("a vessel with no place")?;
            let radius = p.norm();
            still = if last.is_some_and(|l: f64| (l - radius).abs() < 1e-3) { still + 1 } else { 0 };
            last = Some(radius);
            if still >= 3 {
                let at = Place::under(&body, p, s.ut);
                let under = self.surface()?.under(at, radius - body.radius).context("the ground under the pad is unknown")?;
                self.report.metric("pad_height_m", format!("{:.3}{}", under.height, if under.scenery { "" } else { " (terrain, no pad)" }));
                self.site = Some(Site { body, control: [0.0, 0.0, 0.0, 1.0], foot: standing_foot(&body, [p.x, p.y, p.z], under.height), ground: under.height });
                self.read_drawn_at_rest()?;
                return Ok(at);
            }
            self.wait(0.5)?;
        }
        bail!("the vessel does not come to rest on the pad");
    }

    /// The landing legs asked out or in, and waited for: at most `within` s.
    pub fn legs(&mut self, out: bool, within: f64) -> Result<Vec<Leg>> {
        self.link.legs(out)?;
        let end = if out { 1.0 } else { 0.0 };
        let until = self.ut()? + within;
        loop {
            self.wait(0.2)?;
            let legs = self.link.legs_now()?;
            if legs.iter().all(|l| l.out == end) {
                return Ok(legs);
            }
            if self.ut()? > until {
                bail!("the legs are not {} within {within} s: {legs:?}", if out { "out" } else { "in" });
            }
        }
    }

    /// How high the vessel stands: its root part above the ground, m.
    pub fn standing_height(&mut self) -> Result<f64> {
        let (_, under, _) = self.standing()?;
        let radius = self.site()?.body.radius;
        Ok(self.vessel_state()?.position.norm() - radius - under.height)
    }

    pub fn legs_now(&mut self) -> Result<Vec<Leg>> {
        self.link.legs_now()
    }

    /// Stock's read-back differs from the server's pose by a constant (#249):
    /// what it is here.
    fn read_drawn_at_rest(&mut self) -> Result<()> {
        let (mut sum, mut n) = ([0.0; 3], 0.0);
        for _ in 0..50 {
            let Some(e) = self.link.drawn_off()? else { return Ok(()) };
            sum = [0, 1, 2].map(|i| sum[i] + e[i]);
            n += 1.0;
            self.wait(0.05)?;
        }
        let mean = sum.map(|s| s / n);
        self.report.metric("drawn_off_at_rest_m", format!("{:.4} north, {:.4} east, {:.4} up", mean[0], mean[1], mean[2]));
        self.drawn_at_rest = Some(mean);
        Ok(())
    }

    fn watch_drawing(&mut self, ut: f64) -> Result<()> {
        let Some(rest) = self.drawn_at_rest else { return Ok(()) };
        if let Some(e) = self.link.drawn_off()? {
            let off = [0, 1, 2].map(|i| e[i] - rest[i]);
            self.drawn.push((ut, off.iter().map(|x| x * x).sum::<f64>().sqrt()));
        }
        Ok(())
    }

    /// The farthest KSP drew the vessel from the server's between two UTs,
    /// beyond the constant of the read-back, and in how many readings.
    pub fn drawn_between(&self, from: f64, to: f64) -> Option<(f64, usize)> {
        self.drawn_at_rest?;
        let seen: Vec<f64> = self.drawn.iter().filter(|(ut, _)| (from..=to).contains(ut)).map(|(_, e)| *e).collect();
        Some((seen.iter().copied().fold(0.0, f64::max), seen.len()))
    }

    /// Have every terrain quad within `reach` m of `place` that there is.
    fn learn(&mut self, place: Place, reach: f64) -> Result<()> {
        let radius = self.surface()?.radius;
        let steps = (reach / 500.0).ceil() as i32;
        for e in -steps..=steps {
            for n in -steps..=steps {
                let near = place.offset(radius, e as f64 * 500.0, n as f64 * 500.0);
                let Some(key) = self.surface()?.lacks(near) else { continue };
                if let Some(q) = self.link.quad(&key)? {
                    self.surface.as_mut().context("no surface")?.add_quad(&q);
                }
            }
        }
        Ok(())
    }

    /// The level place nearest the pad: under `slope` radians over `across`
    /// metres, on one terrain facet and clear of the site's scenery. Fails
    /// naming the best there was.
    pub fn level_place(&mut self, pad: Place, slope: f64, across: f64, reach: f64) -> Result<Level> {
        self.learn(pad, reach)?;
        let s = self.surface()?;
        let mut best: Option<Level> = None;
        for ring in 1..=(reach / 10.0) as i32 {
            for turn in 0..24 {
                let (sin, cos) = (turn as f64 * std::f64::consts::TAU / 24.0).sin_cos();
                let Some(l) = s.look(cos * ring as f64 * 10.0, sin * ring as f64 * 10.0) else { continue };
                if s.is_level(&l, slope, across) {
                    return Ok(l);
                }
                if best.is_none_or(|b| l.slope < b.slope) && l.margin >= across / 2.0 {
                    best = Some(l);
                }
            }
        }
        bail!("no level place clear of the launch site within {reach} m of the pad; the best is {best:?}");
    }

    pub fn stage(&mut self) -> Result<()> {
        self.link.stage()
    }

    fn state(&mut self) -> Result<(rp::Snapshot, f64)> {
        self.link.snapshot()
    }

    /// Whether the server's physics holds the vessel, and flies it.
    fn is_there(&mut self) -> Result<bool> {
        let vessel = self.vessel;
        let s = self.state()?.0;
        Ok(s.vessels.iter().any(|m| m.vessel == vessel) && s.response.is_some_and(|r| r.vessel == vessel))
    }

    pub fn ut(&mut self) -> Result<f64> {
        Ok(self.state()?.0.ut)
    }

    /// The vessel's moments of inertia now, as the server steers it by.
    pub fn inertia(&mut self) -> Result<(f64, Inertia)> {
        let (site, vessel) = (self.site()?, self.vessel);
        let s = vessel_state(&self.state()?.0, vessel, &site).context("the server's physics does not hold the vessel")?;
        Ok((s.mass, s.inertia))
    }

    /// Fly `programs` to their end, over ground as `over` says. The last
    /// program's hands stay off the controls once it is done if it is a
    /// landing; otherwise the next leg takes over at the same state.
    pub fn fly(&mut self, programs: Vec<Program>, limits: Limits, over: Below) -> Result<Status> {
        Ok(self.steered(programs, limits, over, |_| false)?.0)
    }

    fn vessel_state(&mut self) -> Result<VesselState> {
        let (site, vessel) = (self.site()?, self.vessel);
        vessel_state(&self.state()?.0, vessel, &site).context("the server's physics does not hold the vessel")
    }

    /// The same, up to the first state `there` is true of if that is sooner;
    /// and the last command, not yet given then.
    fn steered(&mut self, programs: Vec<Program>, limits: Limits, over: Below, there: impl Fn(&VesselState) -> bool) -> Result<(Status, Command)> {
        let mut autopilot = Autopilot::new(programs, limits);
        let mut site = self.site()?;
        let (started, mut said, mut n, mut throttle) = (self.ut()?, 0.0, 0usize, 0.0);
        loop {
            let (s, delay) = self.link.snapshot()?;
            let at = s.vessels.iter().find(|m| m.vessel == self.vessel).and_then(|m| m.position.as_ref()).map(|p| Vec3d::new(p.x, p.y, p.z)).context("the vessel is gone")?;
            site.ground = match over {
                Below::Level(height) => height,
                Below::Real => {
                    let foot = at.norm() + site.foot.z - site.body.radius;
                    let place = Place::under(&site.body, at, s.ut);
                    self.surface()?.under(place, foot).with_context(|| format!("the ground under {place:?} is unknown"))?.height
                }
            };
            let state = vessel_state(&s, self.vessel, &site).context("the server's physics does not hold the vessel flown")?;
            let command = autopilot.step(&state, delay);
            let status = *autopilot.status();
            if s.ut - started >= said {
                self.report.step(format!("  {:6.1} s {:?}: {:.1} m up, climbing {:.2} m/s, sideways {:.2} m/s, lean {:.2} degrees, {:.1} m to go", s.ut - started, status.doing, status.height, status.climbing, status.sideways, status.lean.to_degrees(), status.off_place));
                said += 10.0;
            }
            if let Some(fault) = status.fault {
                bail!("the autopilot is in trouble, {fault:?}: {status:?}");
            }
            if self.sas_below.is_some_and(|h| state.height() < h) {
                self.sas_below = None;
                self.switch(Helper::Sas, true)?;
            }
            if there(&state) {
                return Ok((status, command));
            }
            if status.finished {
                if status.touchdown.is_some() {
                    for _ in 0..(self.cut_after / DT).round() as usize {
                        self.give(&Command { throttle, ..Command::HANDS_OFF })?;
                    }
                    self.give(&command)?;
                }
                return Ok((status, command));
            }
            self.give(&command)?;
            throttle = command.throttle;
            n += 1;
            if n % 10 == 0 {
                self.watch_drawing(s.ut)?;
            }
        }
    }

    /// Hands off for `seconds` of the server's time. Whether the vessel is
    /// still there: it may fall over and break up.
    pub fn wait(&mut self, seconds: f64) -> Result<bool> {
        let until = self.ut()? + seconds;
        let mut n = 0usize;
        loop {
            self.give(&Command::HANDS_OFF)?;
            let ut = self.ut()?;
            n += 1;
            if n % 10 == 0 && seconds > 1.0 {
                self.watch_drawing(ut)?;
            }
            if !self.is_there()? {
                return Ok(false);
            }
            if ut >= until {
                return Ok(true);
            }
        }
    }

    /// What is under the vessel now, how far it leans from square to it
    /// (rad), and where it is.
    pub fn standing(&mut self) -> Result<(Place, Under, f64)> {
        let (site, vessel) = (self.site()?, self.vessel);
        let s = vessel_state(&self.state()?.0, vessel, &site).context("the server's physics does not hold the vessel")?;
        let place = Place::under(&site.body, s.position, s.ut);
        let under = self.surface()?.under(place, s.position.norm() - site.body.radius).context("the ground under it is unknown")?;
        Ok((place, under, s.lean()))
    }

    pub fn helpers(&mut self) -> Result<(bool, bool)> {
        self.link.helpers()
    }

    fn give(&mut self, command: &Command) -> Result<()> {
        let started = Instant::now();
        self.link.give(command)?;
        let took = started.elapsed().as_secs_f64();
        let ut = self.ut()?;
        self.took.push((ut, took));
        Ok(())
    }

    /// The longest exchange between two UTs, ms, and the median of all.
    pub fn slowest_ms(&self, from: f64, to: f64) -> Option<(f64, f64)> {
        let mut all: Vec<f64> = self.took.iter().map(|(_, t)| t * 1e3).collect();
        all.sort_by(f64::total_cmp);
        let median = *all.get(all.len() / 2)?;
        let there = self.took.iter().filter(|(ut, _)| (from..=to).contains(ut)).map(|(_, t)| t * 1e3);
        Some((there.fold(0.0, f64::max), median))
    }

    fn switch(&mut self, what: Helper, on: bool) -> Result<()> {
        self.link.switch(what, on)
    }

    pub fn parts(&mut self) -> Result<usize> {
        self.link.parts()
    }

    /// End the flight and run its journal again through the server that
    /// recorded it: every physics step of the vessel.
    pub fn trace(&mut self) -> Result<Traced> {
        self.report.step("the flight's journal, replayed: every step of the server's physics");
        let (data, server) = self.link.files()?;
        replayed(&server, &data, &self.report.dir.join("replay"), Some(self.vessel), None)?.of(&self.body()?, self.vessel)
    }
}

/// The physics of a replay.
struct Replayed(PathBuf);

impl Replayed {
    fn of(&self, body: &Body, vessel: u32) -> Result<Traced> {
        Traced::read(self.text()?, body, vessel)
    }

    /// Of a vessel that may never have been in the physics.
    fn any(&self, body: &Body, vessel: u32) -> Result<Traced> {
        Traced::any(self.text()?, body, vessel)
    }

    fn text(&self) -> Result<impl std::io::BufRead> {
        Ok(std::io::BufReader::new(std::fs::File::open(self.0.join("physics.jsonl")).context("the replay's trace")?))
    }
}

/// The newest journal in a server's `data` directory, replayed into `out`:
/// the physics of one vessel or of all, throughout or `between` two UTs.
fn replayed(server: &Path, data: &Path, out: &Path, vessel: Option<u32>, between: Option<(f64, f64)>) -> Result<Replayed> {
    // Its last records may still be on their way to the disk.
    std::thread::sleep(std::time::Duration::from_millis(1500));
    replay(server, &newest(&data.join("journal"), "nvj")?, out, vessel, between)?;
    Ok(Replayed(out.to_path_buf()))
}

fn newest(dir: &Path, extension: &str) -> Result<PathBuf> {
    let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
    for e in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let e = e?;
        if e.path().extension().is_some_and(|x| x == extension) {
            files.push((e.metadata()?.modified()?, e.path()));
        }
    }
    files.into_iter().max().map(|(_, p)| p).with_context(|| format!("no .{extension} file in {}", dir.display()))
}

fn replay(server: &Path, journal: &Path, out: &Path, vessel: Option<u32>, between: Option<(f64, f64)>) -> Result<()> {
    // The replay empties its own directory of what an earlier one left.
    std::fs::create_dir_all(out)?;
    let run = std::process::Command::new(server)
        .arg("replay").arg(journal).arg("--out").arg(out)
        .args(["--trace", "physics"])
        .args(vessel.iter().flat_map(|v| ["--vessel".to_string(), v.to_string()]))
        .args(between.iter().flat_map(|(from, to)| ["--from".to_string(), format!("ut={from}"), "--to".into(), format!("ut={to}")]))
        .output()
        .with_context(|| format!("running {} replay", server.display()))?;
    if !run.status.success() {
        bail!("the replay of {} failed ({}): {}", journal.display(), run.status, String::from_utf8_lossy(&run.stderr));
    }
    Ok(())
}

/// Fly `job` with no KSP.
pub fn without_ksp(job: &Job, settings: &Settings) -> Finished {
    alone(job, |report, data, server| match job.scenario.run {
        Run::Flight(run) => {
            let link = lockstep::Lockstep::start(settings, data)?;
            *server = Some(link.server.clone());
            run(&mut Flight::new(report, Box::new(link)))
        }
        Run::Mission(run) => {
            let mut mission = mission::Mission::start(report, data)?;
            *server = Some(mission.server());
            run(&mut mission)
        }
        Run::Ksp(_) => bail!("{} needs KSP", job.scenario.name),
    })
}

/// Run `fly` for `job` with a server of its own, whose data directory it is
/// given, and keep what the server leaves. `fly` says which server it
/// started.
fn alone(job: &Job, fly: impl FnOnce(&mut Report, &Path, &mut Option<PathBuf>) -> Result<()>) -> Finished {
    let started = Instant::now();
    let since = SystemTime::now();
    let mut report = Report::new(started, job.dir.clone());
    report.step(format!("--- scenario {} (no KSP)", job.scenario.name));
    let data = job.dir.join("server");
    let mut files = None;
    let result = fly(&mut report, &data, &mut files);
    if let Err(e) = &result {
        println!("\n!!! scenario {} FAILED: {e:#}", job.scenario.name);
    }
    let finished = report.close(job.scenario, job.repeat, "no KSP", started.elapsed().as_secs_f64(), &result);
    if let Some(server) = files {
        let kept = keep_server_files(&data, (finished.verdict != Verdict::Passed).then_some(server.as_path()), since, &job.dir);
        if let Err(e) = kept.and_then(|()| Ok(std::fs::remove_dir_all(&data)?)) {
            println!("could not keep the server's files: {e:#}");
        }
    }
    finished
}

/// Fly a flight in the KSP of `ctx`.
pub fn in_ksp(ctx: &mut Ctx, run: fn(&mut Flight) -> Result<()>) -> Result<()> {
    // The report is the flight's while it flies; the driver the link's.
    let dir = ctx.report.dir.clone();
    let mut report = std::mem::replace(&mut ctx.report, Report::new(Instant::now(), dir));
    let result = run(&mut Flight::new(&mut report, Box::new(ksp::InKsp::new(ctx))));
    ctx.report = report;
    result
}

/// Where real ground is kept: `target/kept-ground`, or `NOVA_KEPT_GROUND`.
pub fn kept_dir() -> PathBuf {
    std::env::var_os("NOVA_KEPT_GROUND").map_or_else(|| crate::install::repository().join("target/kept-ground"), PathBuf::from)
}

/// Keep the ground `journals` (a KSP run's) hold, and print the lie of the
/// land round the launch site.
pub fn keep_ground(journals: &[PathBuf]) -> Result<()> {
    let mut kept = KeptGround::default();
    for j in journals {
        let (records, note) = nova_server::journal::file::read_journal(&std::fs::read(j)?);
        kept.take(&records);
        println!("{}: {} records{}", j.display(), records.len(), note.map_or(String::new(), |n| format!(" ({n})")));
    }
    println!("{} quads, scenery of {:?}, shapes of {} parts", kept.quads.len(), kept.scenery.keys().collect::<Vec<_>>(), kept.geometry.as_ref().map_or(0, |g| g.meshes.len()));
    if !kept.usable() {
        bail!("not enough to fly over: a flight needs terrain, a launch site's scenery and the parts' shapes");
    }
    kept.save(&kept_dir())?;
    println!("kept in {}", kept_dir().display());
    let home = kept.bodies()?.into_iter().find(|b| b.id.0 == 1).ok_or_else(|| anyhow::anyhow!("no Kerbin"))?;
    let catalog = nova_server::catalog::Catalog::builtin();
    let site = catalog.sites().first().ok_or_else(|| anyhow::anyhow!("no launch site"))?;
    let origin = nova_autopilot::Place { latitude: site.latitude, longitude: site.longitude };
    let mut s = surface::Surface::new(&home, origin)?;
    kept.scenery.values().for_each(|x| s.add_scenery(x));
    kept.quads.iter().filter(|((b, _), _)| *b == 1).for_each(|(_, q)| s.add_quad(q));
    println!("the pad at {origin:?}: {:?}, in quad {:?}; kept: {:?}", s.under(origin, 100.0), s.lacks(origin), kept.quads.keys().collect::<Vec<_>>());
    for degrees in (0..360).step_by(15) {
        let (n, e) = (degrees as f64).to_radians().sin_cos();
        let nearest = (0..400).filter_map(|i| s.look(e * 10.0 * i as f64, n * 10.0 * i as f64)).find(|l| s.is_level(l, 0.2f64.to_radians(), 20.0));
        println!("{degrees:4} degrees north of east: {}", nearest.map_or("nothing level".into(), |l| format!("{:.0} m off, {:.3} degrees, {:.1} m high", l.east.hypot(l.north), l.slope.to_degrees(), l.height)));
    }
    println!("the pad's top, m above the radius and degrees from level, each 2 m east (across) and north (down):");
    for n in (-5..=5).rev() {
        let row: Vec<String> = (-5..=5)
            .map(|e| {
                let at = origin.offset(home.radius, e as f64 * 2.0, n as f64 * 2.0);
                s.under(at, 100.0).map_or("-".into(), |u| format!("{:.3}/{:.2}{}", u.height, u.normal.dot(surface::direction(at)).clamp(-1.0, 1.0).acos().to_degrees(), if u.scenery { "" } else { "t" }))
            })
            .collect();
        println!("  {}", row.join("  "));
    }
    Ok(())
}
