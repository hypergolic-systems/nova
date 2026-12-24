//! The client's side of the real-time channel, as KSP is to run it
//! (architecture §5.11; design §5.4, §5.7; the viewer notes,
//! `docs/research/2026-12-17-ksp-as-networked-viewer.md` §1–§6), in Rust:
//! the scripted client tags its samples with it, and tests measure it.
//!
//! - **Baseline**: the earliest-arrival offset of server time from the
//!   client's clock, the largest `server_time − arrival` seen, forgotten at
//!   1 ms a second.
//! - **Lead**: how much later than the baseline says a sample reaches the
//!   server: each snapshot echoes the newest packet's `client_time` and the
//!   ticks the server had run when it came, which is `echo_arrived_tick ·
//!   dt − (client_time + baseline)` of lead it needed; the lead is the 99th
//!   percentile of that over the last 3 s, plus 1 ms, plus one input
//!   interval (so a repeat of a lost sample still arrives in time).
//! - **Tag**: a sample read at `wall` is for tick `ceil((wall + baseline +
//!   lead) / dt) + 1`; each packet repeats the three samples before it.
//! - **Playout** (every vessel): a clock in server time at `wall + offset`,
//!   the offset pulled toward `baseline − delay` (delay: one snapshot
//!   interval plus the 99th percentile of the arrivals' lateness over 3 s,
//!   plus 1 ms) at up to ±2 % of real time with a gain of 2/s, snapped when
//!   more than 250 ms off. Position is a cubic Hermite through the
//!   snapshots' positions and velocities, attitude a Hermite in rotation
//!   vectors through their attitudes and spins; not across a `cut`: one
//!   that leaves the vessel where it was happened as the span began, and it
//!   goes straight from the one place to the other; before one that puts it
//!   somewhere else its motion is carried on; past the newest snapshot it extrapolates with its
//!   acceleration and spin for at most 0.5 s (one cut snapshot after
//!   snapshot is under a push: with what the cuts make of its velocity).
//! - **Prediction** (the flown vessel): from the newest snapshot, the
//!   response model stepped tick by tick as the server's physics steps a
//!   body (`proto/nova_realtime.proto` `ResponseModel`: torque through the
//!   start-of-tick inertia in eight substeps, each with the gyroscopic term
//!   and the momentum's size kept; the force and the client's own gravity
//!   on the centre of mass, the server's velocity-Verlet correction
//!   included), over the samples sent for the ticks the server has not
//!   applied, up to `wall + baseline + lead`. The controls' force and
//!   torque turn with the vessel (they are its actuators'). While the model
//!   says the vessel touches something or an actuator's supply limits it
//!   (`supply_limited`), or (with SAS on) a sample crosses zero on a
//!   rotation axis against the model's controls, it is drawn from the
//!   playout instead.
//! - **A clock that held** (a pause; the server sends nothing while its
//!   clock stands, and its time stands with it): the client that resumes
//!   restarts the clocks' statistics ([`Viewer::restart`]), and drops the
//!   samples sent before (the server let them go too). A pause the client
//!   did not ask for is found by its arrivals: when every snapshot for a
//!   second has an offset below the baseline by more than the snap, the
//!   statistics restart from them. Without this the baseline, forgotten at
//!   1 ms a second, would keep every tag and the prediction a pause's
//!   length ahead. A snapshot merely late (a burst of them follows) is
//!   not a pause.
//! - **Corrections**: when new data moves a pose that was drawn from an
//!   extrapolation or a prediction, the difference is carried as an offset
//!   decaying with a 60 ms half-life; nothing else is corrected, and
//!   nothing is carried across a cut that puts the vessel somewhere else
//!   (drawn as the jump it is). One that only changes its velocity, an
//!   impulse or a split, is no jump.
//!
//! Not here, though KSP's Playout.cs has them: the instants what is drawn
//! goes forward at, the hold while a stage is carried out (StageHold.cs),
//! and the pieces of a split drawn at one instant. They are about a picture
//! that must not leap or go back before a player's eyes, and nothing is
//! drawn here: the scripted client uses the clocks, the tags and the
//! prediction, and [`Viewer::frame`] is the reference for what one frame
//! makes of the snapshots. Nor is the rule that a snapshot which waited in
//! the socket while the client's process stood is not late for it
//! (`Arrival.Since`): KSP stands so in every scene load, and this client
//! loads none. `just viewer-cases` tests the rest.

use std::collections::{BTreeMap, VecDeque};

use nova_physics::{Q, V3};
use nova_proto::realtime as rp;

/// The server's tick, seconds.
pub const DT: f64 = 0.02;
/// Substeps of the server's physics in a tick (its solver iterations).
pub const SUBSTEPS: usize = 8;
/// How long every arrival must be a pause's worth late before the clocks'
/// statistics restart from them, seconds.
pub const LOW_FOR: f64 = 1.0;
/// Above this warp every vessel is on rails and a tick is `DT × rate` of UT.
pub const MAX_PHYSICS_WARP: f64 = 4.0;

#[derive(Clone, Debug)]
pub struct Settings {
    /// Statistics window, seconds.
    pub window: f64,
    /// Added to the delay and the lead, seconds.
    pub safety: f64,
    /// The lead's slack beyond the measured lateness: one input interval.
    pub lead_extra: f64,
    /// The lead before any echo has come back, seconds.
    pub lead_unknown: f64,
    pub slew_max: f64,
    pub slew_gain: f64,
    /// Snap the clock when it is further than this from its target.
    pub snap: f64,
    pub max_extrapolate: f64,
    /// Corrections' half-life, seconds.
    pub half_life: f64,
    /// Older samples repeated in each packet.
    pub repeat: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            window: 3.0,
            safety: 0.001,
            lead_extra: DT,
            lead_unknown: 0.1,
            slew_max: 0.02,
            slew_gain: 2.0,
            snap: 0.25,
            max_extrapolate: 0.5,
            half_life: 0.06,
            repeat: 3,
        }
    }
}

/// Where a vessel's root part is, and its motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: V3,
    pub velocity: V3,
    pub rotation: Q,
    pub angular_velocity: V3,
}

/// How a pose was had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Interpolated,
    Extrapolated,
    /// Older than anything held: the oldest snapshot as it is.
    Held,
    Predicted,
}

fn v3d(v: &Option<rp::Vec3d>) -> V3 {
    v.as_ref().map_or(V3::ZERO, |v| V3::new(v.x, v.y, v.z))
}

fn v3f(v: &Option<rp::Vec3f>) -> V3 {
    v.as_ref().map_or(V3::ZERO, |v| V3::new(v.x as f64, v.y as f64, v.z as f64))
}

fn v3f_ref(v: &rp::Vec3f) -> V3 {
    V3::new(v.x as f64, v.y as f64, v.z as f64)
}

/// A snapshot's motion as a pose.
pub fn pose_of(m: &rp::VesselMotion) -> Pose {
    let q = m.rotation.as_ref().map_or(Q::IDENTITY, |q| Q::from_xyzw(q.x, q.y, q.z, q.w).normalize());
    Pose { position: v3d(&m.position), velocity: v3d(&m.velocity), rotation: q, angular_velocity: v3f(&m.angular_velocity) }
}

/// The rotation vector of `q` (the shorter way round).
pub fn log(q: Q) -> V3 {
    let q = if q.w < 0.0 { -q } else { q };
    q.to_scaled_axis()
}

pub fn exp(v: V3) -> Q {
    Q::from_scaled_axis(v)
}

/// Cubic Hermite from `p0` (tangent `v0`) to `p1` (tangent `v1`) over a span
/// of `h`, at the fraction `s`.
pub fn hermite(p0: V3, v0: V3, p1: V3, v1: V3, h: f64, s: f64) -> V3 {
    let (s2, s3) = (s * s, s * s * s);
    p0 * (2.0 * s3 - 3.0 * s2 + 1.0) + v0 * (h * (s3 - 2.0 * s2 + s)) + p1 * (-2.0 * s3 + 3.0 * s2) + v1 * (h * (s3 - s2))
}

/// The Hermite's rate of change with time (the span `h` a time): the
/// velocity that goes with [`hermite`]'s position.
pub fn hermite_velocity(p0: V3, v0: V3, p1: V3, v1: V3, h: f64, s: f64) -> V3 {
    if h == 0.0 {
        return v0 * (1.0 - s) + v1 * s;
    }
    let s2 = s * s;
    (p0 * (6.0 * s2 - 6.0 * s) + v0 * (h * (3.0 * s2 - 4.0 * s + 1.0)) + p1 * (-6.0 * s2 + 6.0 * s) + v1 * (h * (3.0 * s2 - 2.0 * s))) / h
}

/// Hermite in the rotation vector relative to `q0`, the inertial spins as
/// tangents: exact for a constant spin.
pub fn hermite_rotation(q0: Q, w0: V3, q1: Q, w1: V3, h: f64, s: f64) -> Q {
    let r1 = log(q1 * q0.inverse());
    (exp(hermite(V3::ZERO, w0, r1, w1, h, s)) * q0).normalize()
}

/// The 99th percentile of `xs` (0 for none).
fn p99(mut xs: Vec<f64>) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    xs.sort_by(|a, b| a.total_cmp(b));
    xs[((xs.len() as f64 * 0.99) as usize).min(xs.len() - 1)]
}

/// A body's gravity at `r` (from its centre), the client's own (it knows
/// μ).
pub fn gravity(mu: f64, r: V3) -> V3 {
    let d = r.length();
    if d > 0.0 {
        -r * (mu / (d * d * d))
    } else {
        V3::ZERO
    }
}

/// The controls of a sample, in the response model's row order.
pub fn controls(s: &rp::ControlSample) -> [f64; 7] {
    [s.pitch, s.yaw, s.roll, s.x, s.y, s.z, s.throttle].map(|x| x as f64)
}

/// The flown vessel stepped from `motion` (the snapshot's, at the end of
/// its tick) over one tick per entry of `inputs` (the controls in force in
/// each), with `model`, in `mu`'s gravity, exactly as the server's physics
/// steps it (`ResponseModel`'s comment). Returns the pose after each tick.
pub fn predict(motion: &rp::VesselMotion, model: &rp::ResponseModel, mu: f64, inputs: &[[f64; 7]]) -> Vec<Pose> {
    let start = pose_of(motion);
    let (mut q, mut w) = (start.rotation, start.angular_velocity);
    let local_com = v3f(&model.centre_of_mass);
    let mut com = start.position + q * local_com;
    // The centre of mass's velocity: the root's less the spin's share.
    let mut v = start.velocity + w.cross(q * local_com);
    let (v0, q0) = (v, q);
    let mass = model.mass;
    let inertia = v3f(&model.inertia);
    let axes = model.inertia_axes.as_ref().map_or(Q::IDENTITY, |a| Q::from_xyzw(a.x as f64, a.y as f64, a.z as f64, a.w as f64).normalize());
    let u0 = model.controls.as_ref().map(controls).unwrap_or([0.0; 7]);
    let row = |rows: &[rp::Vec3f], i: usize| rows.get(i).map_or(V3::ZERO, v3f_ref);
    // What the actuators do is the vessel's: kept in its root axes, it
    // turns with it. The air's dependence on velocity and attitude is the
    // model's, about the snapshot.
    let to_root = q0.inverse();
    let (force0, torque0) = (v3f(&model.force), v3f(&model.torque));
    // The gravity of the tick before the first (velocity Verlet's
    // correction): where the centre of mass was a tick earlier.
    let mut last_g = gravity(mu, com - v * DT);
    let h = DT / SUBSTEPS as f64;
    let n = SUBSTEPS as f64;
    let mut out = Vec::with_capacity(inputs.len());
    for u in inputs {
        let (mut f, mut t) = (force0, torque0);
        for i in 0..7 {
            f += row(&model.d_force_d_control, i) * (u[i] - u0[i]);
            t += row(&model.d_torque_d_control, i) * (u[i] - u0[i]);
        }
        let (mut f, mut t) = (q * (to_root * f), q * (to_root * t));
        let dv = v - v0;
        let turned = log(q * q0.inverse());
        for j in 0..3 {
            f += row(&model.d_force_d_velocity, j) * dv[j];
            t += row(&model.d_torque_d_attitude, j) * turned[j];
        }
        // Translation: gravity at the tick's start, the Verlet correction
        // of the last tick's, then the substeps' semi-implicit steps, then
        // the correction of their extra (n+1)/(2n)·g·dt² to ½·g·dt².
        let g = gravity(mu, com);
        v += (g - last_g) * (DT / 2.0);
        last_g = g;
        let a = f / mass + g;
        for _ in 0..SUBSTEPS {
            v += a * h;
            com += v * h;
        }
        com -= g * (DT * DT / (2.0 * n));
        // Rotation: the torque's change of spin through the inertia at the
        // tick's start, in substeps, each with the gyroscopic term (the
        // momentum's size kept) and the turn.
        let principal = q * axes;
        let dw = principal * ((principal.inverse() * t) / inertia * h);
        for _ in 0..SUBSTEPS {
            w += dw;
            let principal = q * axes;
            let wp = principal.inverse() * w;
            let momentum = inertia * wp;
            let total = momentum - wp.cross(momentum) * h;
            if total.length_squared() != 0.0 {
                w = principal * (total * (momentum.length_squared() / total.length_squared()).sqrt() / inertia);
            }
            // Rapier's linearised turn: (ωh/2, 1) times q, normalised.
            let half = w * (h * 0.5);
            q = (Q::from_xyzw(half.x, half.y, half.z, 1.0) * q).normalize();
        }
        let arm = q * local_com;
        out.push(Pose { position: com - arm, velocity: v - w.cross(arm), rotation: q, angular_velocity: w });
    }
    out
}

/// The viewer: snapshots as they arrive, the clocks, the samples sent.
pub struct Viewer {
    pub settings: Settings,
    epoch: u32,
    /// Snapshots of the epoch, ascending tick.
    buffer: Vec<rp::Snapshot>,
    /// (arrival, server_time − arrival) over the window.
    arrivals: VecDeque<(f64, f64)>,
    baseline: Option<(f64, f64)>,
    /// (arrival, lateness of a client packet) over the window.
    echoes: VecDeque<(f64, f64)>,
    last_echo: f64,
    /// The playout clock's offset from the wall, and the prediction's.
    play_offset: Option<f64>,
    predict_offset: Option<f64>,
    last_wall: Option<f64>,
    /// Samples sent, by the tick each is for.
    pub sent: BTreeMap<u64, rp::ControlSample>,
    /// The drawn poses' corrections (position, rotation vector) and whether
    /// the last pose drawn could be contradicted, per vessel.
    corrections: BTreeMap<u32, (V3, V3, bool)>,
    /// Per-vessel SAS, for the prediction's fallback.
    pub sas: BTreeMap<u32, bool>,
    /// Since when every arrival's offset has been below the baseline by
    /// more than the snap, and the highest of them.
    low: Option<(f64, f64)>,
    /// How often the clocks' statistics were restarted after the server's
    /// clock held.
    pub restarts: u64,
    /// Server seconds per wall second (`pace_of` the newest snapshot), and
    /// where the paced clock stood (wall, paced) when it last changed.
    pace: f64,
    pace_anchor: Option<(f64, f64)>,
    /// How often the pace changed.
    pub pace_changes: u64,
    // Statistics.
    pub interval: f64,
    pub spread: f64,
    pub lead: f64,
    pub delay: f64,
    pub received: u64,
}

impl Default for Viewer {
    fn default() -> Self {
        Viewer::new(Settings::default())
    }
}

/// What a frame draws for one vessel.
#[derive(Clone, Copy, Debug)]
pub struct Drawn {
    pub pose: Pose,
    pub mode: Mode,
    /// The server time it is the pose at.
    pub tau: f64,
}

impl Viewer {
    pub fn new(settings: Settings) -> Viewer {
        Viewer {
            settings,
            epoch: 0,
            buffer: Vec::new(),
            arrivals: VecDeque::new(),
            baseline: None,
            echoes: VecDeque::new(),
            last_echo: f64::NAN,
            play_offset: None,
            predict_offset: None,
            last_wall: None,
            sent: BTreeMap::new(),
            corrections: BTreeMap::new(),
            sas: BTreeMap::new(),
            low: None,
            restarts: 0,
            pace: 1.0,
            pace_anchor: None,
            pace_changes: 0,
            interval: DT,
            spread: 0.0,
            lead: Settings::default().lead_unknown,
            delay: 0.0,
            received: 0,
        }
    }

    /// The server's clock starts again after holding (the client resumed
    /// it): what was measured of it before is of another clock, and the
    /// samples sent for it are for no tick the player meant.
    ///
    /// The clocks' offsets are of the old clock too: kept, a pause too
    /// short for a clock to snap would leave it a pause's length ahead.
    /// (KSP's Playout.cs also eases what is drawn on from where it was;
    /// nothing is drawn here.)
    pub fn restart(&mut self) {
        self.restart_statistics();
        self.play_offset = None;
        self.predict_offset = None;
    }

    fn restart_statistics(&mut self) {
        self.baseline = None;
        self.arrivals.clear();
        self.echoes.clear();
        self.sent.clear();
        self.low = None;
        self.restarts += 1;
    }

    /// `wall` on the paced clock: the wall scaled by the server's pace since
    /// the pace last changed (architecture §6: at physics warp the server
    /// runs more ticks a second, and its time passes at the rate times the
    /// wall). As C#'s `Playout.Paced`.
    pub fn paced(&self, wall: f64) -> f64 {
        self.pace_anchor.map_or(wall, |(w, p)| p + (wall - w) * self.pace)
    }

    /// A snapshot that arrived at `wall` gives the pace: a new one restarts
    /// the statistics, which were of the clock at the old one.
    fn take_pace(&mut self, s: &rp::Snapshot, wall: f64) {
        let p = pace_of(s);
        if p == self.pace {
            return;
        }
        self.pace_anchor = Some((wall, self.paced(wall)));
        self.pace = p;
        self.pace_changes += 1;
        self.restart_statistics();
    }

    /// The newest snapshot held.
    pub fn newest(&self) -> Option<&rp::Snapshot> {
        self.buffer.last()
    }

    /// The baseline, if any snapshot has arrived.
    pub fn baseline(&self) -> Option<f64> {
        self.baseline.map(|b| b.0)
    }

    /// A snapshot that arrived at `wall` (stamped on arrival), taken in.
    pub fn observe(&mut self, s: rp::Snapshot, wall: f64) {
        if let Some(s) = self.stats(s, wall) {
            let _ = self.insert(s);
        }
    }

    /// The clocks' statistics from a snapshot that arrived at `wall`; the
    /// snapshot back if it is of the timeline held.
    fn stats(&mut self, s: rp::Snapshot, wall: f64) -> Option<rp::Snapshot> {
        if s.epoch < self.epoch {
            return None;
        }
        if s.epoch > self.epoch {
            // A new timeline: nothing of the old one is drawn or replayed.
            self.epoch = s.epoch;
            self.buffer.clear();
            self.sent.clear();
            self.corrections.clear();
        }
        self.received += 1;
        self.take_pace(&s, wall);
        let o = s.server_time - self.paced(wall);
        // The server's clock held (a pause): server time stood while the
        // wall ran on, so every offset since is lower by the pause.
        if self.baseline.is_some_and(|(b, _)| o < b - self.settings.snap) {
            let (since, high) = self.low.get_or_insert((wall, o));
            *high = high.max(o);
            if wall - *since >= LOW_FOR {
                let high = *high;
                self.restart_statistics();
                self.baseline = Some((high, wall));
            }
        } else {
            self.low = None;
        }
        self.baseline = Some(match self.baseline {
            None => (o, wall),
            Some((b, at)) => (o.max(b - 0.001 * (wall - at).max(0.0)), wall.max(at)),
        });
        self.arrivals.push_back((wall, o));
        let baseline = self.baseline.map_or(o, |b| b.0);
        if s.echo_client_time != 0.0 && s.echo_client_time != self.last_echo && s.echo_client_time.is_finite() {
            self.last_echo = s.echo_client_time;
            let late = s.echo_arrived_tick as f64 * DT - (self.paced(s.echo_client_time) + baseline);
            self.echoes.push_back((wall, late));
        }
        while self.arrivals.front().is_some_and(|a| a.0 < wall - self.settings.window) {
            self.arrivals.pop_front();
        }
        while self.echoes.front().is_some_and(|a| a.0 < wall - self.settings.window) {
            self.echoes.pop_front();
        }
        self.spread = p99(self.arrivals.iter().map(|a| baseline - a.1).collect());
        self.lead = if self.echoes.is_empty() {
            self.settings.lead_unknown
        } else {
            p99(self.echoes.iter().map(|e| e.1).collect()) + self.settings.safety + self.settings.lead_extra
        };
        Some(s)
    }

    /// Hold a snapshot, in tick order; the samples the server has passed
    /// are let go (a few kept).
    fn insert(&mut self, s: rp::Snapshot) -> bool {
        let applied = s.last_input_tick.max(s.tick.saturating_sub(1000));
        if self.newest().is_none_or(|n| s.tick > n.tick) {
            self.sent = self.sent.split_off(&applied.saturating_sub(4));
        }
        let i = self.buffer.partition_point(|b| b.tick < s.tick);
        if self.buffer.get(i).is_some_and(|b| b.tick == s.tick) {
            return false;
        }
        self.buffer.insert(i, s);
        // A second of the past is enough to draw from.
        if let Some(newest) = self.buffer.last().map(|b| b.server_time) {
            let keep = self.buffer.partition_point(|b| b.server_time < newest - 2.0).min(self.buffer.len().saturating_sub(2));
            self.buffer.drain(..keep);
        }
        let mut iv = f64::MAX;
        for p in self.buffer.windows(2) {
            let d = p[1].server_time - p[0].server_time;
            if d > 1e-6 && d < iv {
                iv = d;
            }
        }
        if iv != f64::MAX {
            self.interval = iv;
        }
        true
    }

    /// Whether `fresh` (just held) breaks `vessel`'s motion at or before
    /// `tau`: a cut, or a structure revision other than the snapshot's
    /// before it.
    fn cut_at_or_before(&self, fresh: &rp::Snapshot, vessel: u32, tau: f64) -> bool {
        if fresh.server_time > tau {
            return false;
        }
        let Some(m) = fresh.vessels.iter().find(|m| m.vessel == vessel) else { return false };
        if m.cut {
            return true;
        }
        self.buffer
            .iter()
            .filter(|b| b.tick < fresh.tick)
            .rev()
            .find_map(|b| b.vessels.iter().find(|x| x.vessel == vessel))
            .is_some_and(|before| before.structure_revision != m.structure_revision)
    }

    /// The tick a sample read at `wall` is for; `None` before any snapshot.
    pub fn tag(&self, wall: f64) -> Option<u64> {
        let b = self.baseline()?;
        let x = ((self.paced(wall) + b + self.lead) / DT).ceil();
        (x.is_finite() && x >= 0.0).then_some(x as u64 + 1)
    }

    /// Remember a sample sent (for replay), and give the packet's samples:
    /// it and the ones before it, newest first.
    pub fn send(&mut self, sample: rp::ControlSample) -> Vec<rp::ControlSample> {
        self.sent.insert(sample.tick, sample);
        self.sent.range(..=sample.tick).rev().take(self.settings.repeat + 1).map(|(_, s)| *s).collect()
    }

    /// Move the clocks to `wall`: returns the playout's render time and the
    /// prediction's.
    pub fn clocks(&mut self, wall: f64) -> Option<(f64, f64)> {
        let baseline = self.baseline()?;
        let dw = self.last_wall.map_or(0.0, |l| (self.paced(wall) - self.paced(l)).max(0.0));
        self.last_wall = Some(wall);
        self.delay = self.interval + self.spread + self.settings.safety;
        let slew = |offset: &mut Option<f64>, target: f64, s: &Settings| {
            match offset {
                Some(o) if (target - *o).abs() <= s.snap => {
                    *o += (s.slew_gain * (target - *o)).clamp(-s.slew_max, s.slew_max) * dw;
                }
                _ => *offset = Some(target),
            }
        };
        let settings = self.settings.clone();
        slew(&mut self.play_offset, baseline - self.delay, &settings);
        slew(&mut self.predict_offset, baseline + self.lead, &settings);
        let paced = self.paced(wall);
        Some((paced + self.play_offset?, paced + self.predict_offset?))
    }

    /// The snapshot before `fresh` (one held) that has `vessel`, and its
    /// motion there.
    fn motion_before(&self, fresh: &rp::Snapshot, vessel: u32) -> Option<(&rp::Snapshot, &rp::VesselMotion)> {
        let earlier = self.buffer.iter().filter(|b| b.tick < fresh.tick).rev();
        earlier.filter_map(|b| Some((b, b.vessels.iter().find(|m| m.vessel == vessel)?))).next()
    }

    /// Whether `vessel` is somewhere else in `fresh` (one held) than the
    /// snapshot before had it going: an impulse or a split cuts its motion
    /// and leaves it where it is, within what the change of its velocity
    /// makes in the time between the two.
    fn displaced(&self, fresh: &rp::Snapshot, vessel: u32) -> bool {
        let Some(m) = fresh.vessels.iter().find(|m| m.vessel == vessel) else { return true };
        let Some((s, before)) = self.motion_before(fresh, vessel) else { return true };
        moved_elsewhere(before, m, (fresh.server_time - s.server_time) * rate(fresh))
    }

    /// `m`'s acceleration, `m` being `vessel`'s motion in `s`. A cut motion
    /// says none; cut tick after tick, it is what the cuts made of the
    /// velocity over the last few ([`PUSHED_OVER`]).
    fn pushed(&self, s: &rp::Snapshot, m: &rp::VesselMotion) -> V3 {
        if !m.cut || rate(s) != 1.0 {
            return v3f(&m.acceleration);
        }
        let (mut first, mut back) = ((s, m), 0);
        while back < PUSHED_OVER {
            let Some((b, before)) = self.motion_before(first.0, m.vessel) else { break };
            if !before.cut || before.body != m.body || before.structure_revision != m.structure_revision || self.displaced(first.0, m.vessel) {
                break;
            }
            first = (b, before);
            back += 1;
        }
        if back < 2 {
            return v3f(&m.acceleration);
        }
        (v3d(&m.velocity) - v3d(&first.1.velocity)) / (s.server_time - first.0.server_time)
    }

    /// `vessel`'s pose at server time `tau` from the snapshots.
    pub fn playout(&self, vessel: u32, tau: f64) -> Option<(Pose, Mode)> {
        let motion = |s: &rp::Snapshot| s.vessels.iter().find(|m| m.vessel == vessel).cloned();
        let held: Vec<(&rp::Snapshot, rp::VesselMotion)> = self.buffer.iter().filter_map(|s| motion(s).map(|m| (s, m))).collect();
        let (last_s, last_m) = held.last()?;
        if tau >= last_s.server_time {
            let mut dt = (tau - last_s.server_time) * rate(last_s);
            let mut mode = Mode::Extrapolated;
            if dt > self.settings.max_extrapolate {
                dt = self.settings.max_extrapolate;
                mode = Mode::Held;
            }
            return Some((carry(last_m, dt, self.pushed(last_s, last_m)), mode));
        }
        let (first_s, first_m) = held.first()?;
        if tau <= first_s.server_time {
            return Some((pose_of(first_m), Mode::Held));
        }
        let i = held.partition_point(|(s, _)| s.server_time <= tau);
        let ((sa, ma), (sc, mc)) = (&held[i - 1], &held[i]);
        let (a, c) = (pose_of(ma), pose_of(mc));
        if mc.cut || ma.structure_revision != mc.structure_revision {
            // Moved through the tick at the speed its impulses leave it, as
            // the server moves it.
            let span = sc.ut - sa.ut;
            if span > 0.0 && span <= self.settings.max_extrapolate && !moved_elsewhere(ma, mc, span) {
                let part = (tau - sa.server_time) / (sc.server_time - sa.server_time);
                let (way, turn) = (c.position - a.position, log(c.rotation * a.rotation.inverse()));
                let pose = Pose {
                    position: a.position + way * part,
                    velocity: way / span,
                    rotation: (exp(turn * part) * a.rotation).normalize(),
                    angular_velocity: turn / span,
                };
                return Some((pose, Mode::Interpolated));
            }
            // Not across a jump: the motion before it, carried on.
            let dt = (tau - sa.server_time) * rate(sa);
            return Some((carry(ma, dt, self.pushed(sa, ma)), Mode::Extrapolated));
        }
        let s = (tau - sa.server_time) / (sc.server_time - sa.server_time);
        let h = sc.ut - sa.ut;
        let pose = Pose {
            position: hermite(a.position, a.velocity, c.position, c.velocity, h, s),
            velocity: hermite_velocity(a.position, a.velocity, c.position, c.velocity, h, s),
            rotation: hermite_rotation(a.rotation, a.angular_velocity, c.rotation, c.angular_velocity, h, s),
            angular_velocity: a.angular_velocity * (1.0 - s) + c.angular_velocity * s,
        };
        Some((pose, Mode::Interpolated))
    }

    /// The controls in force at each tick after the newest snapshot up to
    /// `last`: the sample sent for the tick, else the one before it, else
    /// the model's (the last the server applied).
    pub fn inputs_to(&self, last: u64) -> Option<Vec<[f64; 7]>> {
        let s = self.newest()?;
        let model = s.response.as_ref()?;
        let mut u = model.controls.as_ref().map(controls).unwrap_or([0.0; 7]);
        // A sample for a tick the snapshot ran and the server did not
        // apply came too late: it is not in force.
        Some(
            (s.tick + 1..=last)
                .map(|t| {
                    if let Some(sample) = self.sent.get(&t) {
                        u = controls(sample);
                    }
                    u
                })
                .collect(),
        )
    }

    /// The flown vessel predicted to the end of tick `tick` (after the
    /// newest snapshot), with `mu` its body's gravity; `None` when it is to
    /// be drawn from the playout: no model, in contact, an actuator's
    /// supply limiting it, or (SAS on) a sample crossing zero on a rotation
    /// axis against the model's.
    pub fn predict_tick(&self, vessel: u32, tick: u64, mu: f64) -> Option<Pose> {
        let s = self.newest()?;
        if tick <= s.tick {
            return None;
        }
        let model = s.response.as_ref().filter(|m| m.vessel == vessel && !m.contact && !m.supply_limited)?;
        let motion = s.vessels.iter().find(|m| m.vessel == vessel)?;
        let inputs = self.inputs_to(tick)?;
        if self.sas.get(&vessel).copied().unwrap_or(false) {
            let u0 = model.controls.as_ref().map(controls).unwrap_or([0.0; 7]);
            let crosses = inputs.iter().any(|u| (0..3).any(|i| u[i] * u0[i] < 0.0 || (u[i] == 0.0) != (u0[i] == 0.0)));
            if crosses {
                return None;
            }
        }
        predict(motion, model, mu, &inputs).pop()
    }

    /// The flown vessel predicted to server time `tau`: the whole ticks,
    /// then the rest of the last one extrapolated. Behind the newest
    /// snapshot (its clock is trimmed slowly, and can stand there for seconds
    /// after a change of lead), where the snapshots have it.
    pub fn predict_at(&self, vessel: u32, tau: f64, mu: f64) -> Option<Pose> {
        let s = self.newest()?;
        let max = s.server_time + self.settings.max_extrapolate;
        let tau = tau.min(max);
        let whole = (tau / DT).floor() as u64;
        let (base, at) = if whole > s.tick {
            (self.predict_tick(vessel, whole, mu)?, whole as f64 * DT)
        } else {
            self.predict_tick(vessel, s.tick + 1, mu)?;
            if tau < s.server_time {
                return self.playout(vessel, tau).map(|(pose, _)| pose);
            }
            // Within the tick after the snapshot: from it.
            (pose_of(s.vessels.iter().find(|m| m.vessel == vessel)?), s.server_time)
        };
        let dt = (tau - at).max(0.0) * rate(s);
        Some(Pose {
            position: base.position + base.velocity * dt,
            rotation: (exp(base.angular_velocity * dt) * base.rotation).normalize(),
            ..base
        })
    }

    /// A pose for `vessel` at the frame's render times, raw: predicted when
    /// it is the flown one (`flown`) and the prediction holds, else from
    /// the playout. `mu` is the vessel's body's.
    fn raw(&self, vessel: u32, flown: bool, taus: (f64, f64), mu: f64) -> Option<Drawn> {
        if flown {
            if let Some(p) = self.predict_at(vessel, taus.1, mu) {
                return Some(Drawn { pose: p, mode: Mode::Predicted, tau: taus.1 });
            }
        }
        let (pose, mode) = self.playout(vessel, taus.0)?;
        Some(Drawn { pose, mode, tau: taus.0 })
    }

    /// One frame at `wall`: the snapshots that arrived since the last
    /// (each stamped when it arrived) taken in, the clocks moved, and what
    /// each of `vessels` (id, flown, its body's μ) is drawn at. New data
    /// that contradicts a pose drawn from an extrapolation or a prediction
    /// is carried as a correction that decays (60 ms half-life); an
    /// interpolated pose meets the next segment smoothly and is never
    /// corrected, and a cut that puts the vessel somewhere else is drawn as
    /// a jump, never carried as a correction. Of a frame's arrivals only the newest timeline's are
    /// held.
    pub fn frame(&mut self, wall: f64, arrivals: Vec<(rp::Snapshot, f64)>, vessels: &[(u32, bool, f64)]) -> BTreeMap<u32, Drawn> {
        let before_clock = self.last_wall;
        let mut fresh = Vec::new();
        for (s, at) in arrivals {
            if let Some(s) = self.stats(s, at) {
                fresh.push(s);
            }
        }
        // A later arrival of this frame may have begun a new timeline: what
        // came before it of the old one is not held.
        fresh.retain(|s| s.epoch == self.epoch);
        let Some(taus) = self.clocks(wall) else { return BTreeMap::new() };
        let dw = before_clock.map_or(0.0, |l| (wall - l).max(0.0));
        let before: BTreeMap<u32, Drawn> = vessels
            .iter()
            .filter(|(id, _, _)| self.corrections.get(id).is_some_and(|c| c.2))
            .filter_map(|&(id, flown, mu)| self.raw(id, flown, taus, mu).map(|d| (id, d)))
            .collect();
        // The server time what is held can be drawn to, before and after,
        // and the UT that is short of a later one.
        let reach = |v: &Viewer| v.newest().map(|n| (n.server_time + v.settings.max_extrapolate, rate(n)));
        let short_of = |reach: Option<(f64, f64)>, tau: f64| reach.map_or(0.0, |(end, rate)| (tau - end).max(0.0) * rate);
        let held_to = reach(self);
        let mut held = Vec::new();
        for s in fresh {
            if self.insert(s.clone()) {
                held.push(s);
            }
        }
        let holds_to = reach(self);
        let k = (-(2f64.ln()) * dw / self.settings.half_life).exp();
        let mut out = BTreeMap::new();
        for &(id, flown, mu) in vessels {
            let Some(raw) = self.raw(id, flown, taus, mu) else { continue };
            let cut = held.iter().any(|s| self.cut_at_or_before(s, id, raw.tau) && self.displaced(s, id));
            let c = self.corrections.entry(id).or_insert((V3::ZERO, V3::ZERO, false));
            if cut {
                c.0 = V3::ZERO;
                c.1 = V3::ZERO;
            } else if let Some(b) = before.get(&id) {
                // Past the cap the old data's pose is for an earlier time.
                let dt = short_of(held_to, raw.tau) - short_of(holds_to, raw.tau);
                c.0 += b.pose.position + b.pose.velocity * dt - raw.pose.position;
                c.1 += log(b.pose.rotation * raw.pose.rotation.inverse());
            }
            c.0 *= k;
            c.1 *= k;
            c.2 = raw.mode != Mode::Interpolated;
            let pose = Pose { position: raw.pose.position + c.0, rotation: (exp(c.1) * raw.pose.rotation).normalize(), ..raw.pose };
            out.insert(id, Drawn { pose, ..raw });
        }
        out
    }
}

/// How many snapshots back a push is measured over.
const PUSHED_OVER: usize = 5;

/// Whether `m`, `dt` of UT after `before`, is somewhere else than `before`
/// had it going, beyond what the change of its velocity makes in that time.
fn moved_elsewhere(before: &rp::VesselMotion, m: &rp::VesselMotion, dt: f64) -> bool {
    if before.body != m.body {
        return true;
    }
    let (on, now) = (carry(before, dt, v3f(&before.acceleration)), pose_of(m));
    (now.position - on.position).length() > 0.1 + (now.velocity - on.velocity).length() * dt
        || log(now.rotation * on.rotation.inverse()).length() > 0.05 + (now.angular_velocity - on.angular_velocity).length() * dt
}

/// `m`'s motion carried on for `dt` of UT with the acceleration `a`.
fn carry(m: &rp::VesselMotion, dt: f64, a: V3) -> Pose {
    let p = pose_of(m);
    Pose {
        position: p.position + p.velocity * dt + a * (0.5 * dt * dt),
        velocity: p.velocity + a * dt,
        rotation: (exp(p.angular_velocity * dt) * p.rotation).normalize(),
        angular_velocity: p.angular_velocity,
    }
}

/// Server seconds per wall second while `s` is the newest: the warp rate at
/// physics warp and below real time (that many times 50 ticks a second),
/// 1 above it.
pub fn pace_of(s: &rp::Snapshot) -> f64 {
    if s.warp_rate > 0.0 && s.warp_rate <= MAX_PHYSICS_WARP { s.warp_rate } else { 1.0 }
}

/// UT seconds per server second while `s` is the newest: the warp rate on
/// rails, 1 at physics warp and below (each tick one step of UT).
pub fn rate(s: &rp::Snapshot) -> f64 {
    if s.warp_rate > MAX_PHYSICS_WARP { s.warp_rate } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hermite in rotation vectors is exact for a constant spin; Hermite in
    /// position is exact for a constant acceleration.
    #[test]
    fn hermite_is_exact_for_constant_spin_and_acceleration() {
        let (q0, w) = (Q::from_scaled_axis(V3::new(0.3, -0.2, 0.9)), V3::new(1.5, -0.7, 2.0));
        let h = 0.02;
        let q1 = exp(w * h) * q0;
        for s in [0.1, 0.5, 0.9] {
            let q = hermite_rotation(q0, w, q1, w, h, s);
            assert!(q.angle_between(exp(w * h * s) * q0) < 1e-12);
        }
        let (p0, v0, a) = (V3::new(1.0, 2.0, 3.0), V3::new(10.0, -5.0, 2.0), V3::new(0.0, -9.8, 1.0));
        let at = |t: f64| p0 + v0 * t + a * (0.5 * t * t);
        let p = hermite(p0, v0, at(h), v0 + a * h, h, 0.25);
        assert!((p - at(0.25 * h)).length() < 1e-12);
    }

    /// The tag is the design's formula, and moves on with the wall.
    #[test]
    fn a_sample_is_tagged_ahead_by_the_lead() {
        let mut v = Viewer::default();
        let s = rp::Snapshot { tick: 100, server_time: 2.0, epoch: 1, ..Default::default() };
        v.observe(s, 10.0);
        // Baseline −8: server time is wall − 8 on the fastest path.
        let t = v.tag(10.0).unwrap();
        assert_eq!(t, ((10.0 - 8.0 + v.lead) / DT).ceil() as u64 + 1);
        assert!(v.tag(10.5).unwrap() > t);
    }

    fn flown(contact: bool, pitch: f32) -> rp::Snapshot {
        let v3 = |x: f32| Some(rp::Vec3f { x, y: x, z: x });
        rp::Snapshot {
            tick: 10,
            server_time: 0.2,
            epoch: 1,
            warp_rate: 1.0,
            vessels: vec![rp::VesselMotion {
                vessel: 5,
                position: Some(rp::Vec3d { x: 700_000.0, y: 0.0, z: 0.0 }),
                velocity: Some(rp::Vec3d { x: 0.0, y: 2200.0, z: 0.0 }),
                rotation: Some(rp::Quatd { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
                ..Default::default()
            }],
            response: Some(rp::ResponseModel {
                vessel: 5,
                mass: 1000.0,
                inertia: v3(100.0),
                contact,
                d_torque_d_control: vec![rp::Vec3f { x: 50.0, y: 0.0, z: 0.0 }],
                controls: Some(rp::ControlSample { pitch, ..Default::default() }),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    /// A frame that drains a snapshot of one epoch and then one of the next
    /// holds only the new timeline's (nothing interpolated across a
    /// quickload).
    #[test]
    fn a_new_timeline_within_one_frame_holds_nothing_of_the_old() {
        let snap = |tick: u64, epoch: u32, x: f64| rp::Snapshot {
            tick,
            server_time: tick as f64 * DT,
            epoch,
            warp_rate: 1.0,
            vessels: vec![rp::VesselMotion { vessel: 1, position: Some(rp::Vec3d { x, y: 0.0, z: 0.0 }), ..Default::default() }],
            ..Default::default()
        };
        let mut v = Viewer::default();
        v.frame(0.5, vec![(snap(10, 5, 0.0), 0.5)], &[(1, false, 0.0)]);
        v.frame(0.52, vec![(snap(11, 5, 1.0), 0.52), (snap(12, 6, 777.0), 0.52)], &[(1, false, 0.0)]);
        assert_eq!(v.buffer.len(), 1);
        assert_eq!(v.buffer[0].epoch, 6);
    }

    /// A cut that puts the vessel somewhere else, arriving while it is
    /// drawn by extrapolation, is drawn as the jump it is: no correction
    /// carried across it.
    #[test]
    fn no_correction_is_carried_across_a_cut() {
        let snap = |tick: u64, x: f64, cut: bool| rp::Snapshot {
            tick,
            server_time: tick as f64 * DT,
            epoch: 1,
            warp_rate: 1.0,
            vessels: vec![rp::VesselMotion {
                vessel: 1,
                position: Some(rp::Vec3d { x: x + 100.0 * tick as f64 * DT, y: 0.0, z: 0.0 }),
                velocity: Some(rp::Vec3d { x: 100.0, y: 0.0, z: 0.0 }),
                cut,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut v = Viewer::default();
        let w0 = 10.0;
        v.frame(w0 + DT, vec![(snap(1, 0.0, false), w0 + DT)], &[(1, false, 0.0)]);
        let mut wall = w0 + 2.0 * DT;
        v.frame(wall, vec![(snap(2, 0.0, false), wall)], &[(1, false, 0.0)]);
        let mut tau = 0.0;
        while tau < 3.2 * DT {
            wall += 0.004;
            tau = v.frame(wall, vec![], &[(1, false, 0.0)])[&1].tau;
        }
        wall += 0.004;
        let drawn = v.frame(wall, vec![(snap(3, -10.0, true), wall), (snap(4, -10.0, false), wall)], &[(1, false, 0.0)])[&1];
        let (raw, _) = v.playout(1, drawn.tau).unwrap();
        assert!((drawn.pose.position - raw.position).length() < 1e-9, "a correction carried across the cut");
    }

    /// A knock between two snapshots held is no jump as the picture gets to
    /// the second: the vessel goes through the tick at the speed it is left
    /// with, as the server moves it.
    #[test]
    fn a_knock_between_two_snapshots_is_no_jump() {
        let snap = |tick: u64, x: f64, v: f64, cut: bool| rp::Snapshot {
            tick,
            server_time: tick as f64 * DT,
            ut: tick as f64 * DT,
            epoch: 1,
            warp_rate: 1.0,
            vessels: vec![rp::VesselMotion { vessel: 1, position: Some(rp::Vec3d { x, y: 0.0, z: 0.0 }), velocity: Some(rp::Vec3d { x: v, y: 0.0, z: 0.0 }), cut, ..Default::default() }],
            ..Default::default()
        };
        let mut v = Viewer::default();
        v.observe(snap(1, 0.0, 340.0, false), DT);
        v.observe(snap(2, 344.1 * DT, 344.1, true), 2.0 * DT);
        for part in [0.0, 0.3, 0.7, 0.999_999, 1.0] {
            let x = v.playout(1, (1.0 + part) * DT).unwrap().0.position.x;
            assert!((x - 344.1 * DT * part).abs() < 1e-6, "{part} of the way: {x} m");
        }
    }

    /// A vessel braked by a cut every tick, the snapshots stopping for 0.2 s:
    /// it is drawn on under the push the cuts were, and no step is seen when
    /// they come again. The first cut, an impulse out of nowhere, is eased
    /// away and not jumped.
    #[test]
    fn a_cut_every_tick_is_a_push() {
        let (dv, start) = (-1.5, 50u64);
        let snap = |tick: u64| {
            let n = tick.saturating_sub(start) as f64;
            rp::Snapshot {
                tick,
                server_time: tick as f64 * DT,
                ut: tick as f64 * DT,
                epoch: 1,
                warp_rate: 1.0,
                vessels: vec![rp::VesselMotion {
                    vessel: 1,
                    position: Some(rp::Vec3d { x: 300.0 * tick as f64 * DT + 0.5 * dv * n * n * DT, y: 0.0, z: 0.0 }),
                    velocity: Some(rp::Vec3d { x: 300.0 + dv * n, y: 0.0, z: 0.0 }),
                    cut: n > 0.0,
                    ..Default::default()
                }],
                ..Default::default()
            }
        };
        let mut v = Viewer::default();
        let (mut wall, mut tick) = (10.0, 0u64);
        let mut last: Option<Drawn> = None;
        for frame in 0..300 {
            wall += 1.0 / 60.0;
            let mut got = Vec::new();
            while 10.0 + (tick + 1) as f64 * DT <= wall && !(100..112).contains(&frame) {
                tick += 1;
                got.push((snap(tick), wall));
            }
            let Some(d) = v.frame(wall, got, &[(1, false, 0.0)]).remove(&1) else { continue };
            if let Some(l) = last.filter(|_| frame > 10) {
                assert!(d.tau > l.tau, "frame {frame}: drawn back");
                let on = l.pose.position + (l.pose.velocity + d.pose.velocity) * (0.5 * (d.tau - l.tau));
                assert!((d.pose.position - on).length() < 0.06, "frame {frame}: {} m off", (d.pose.position - on).length());
            }
            last = Some(d);
        }
    }

    /// Design §5.7: in contact, or with SAS on and a sample crossing zero
    /// on a rotation axis against the model's controls, the flown vessel is
    /// drawn from the playout; otherwise it is predicted, the samples sent
    /// for the ticks after the snapshot in force.
    #[test]
    fn the_prediction_gives_way_to_the_playout_where_its_model_does_not_hold() {
        let mu = 3.5316e12;
        let mut v = Viewer::default();
        v.observe(flown(true, 1.0), 0.0);
        assert!(v.predict_tick(5, 12, mu).is_none(), "in contact");
        let mut v = Viewer::default();
        v.observe(flown(false, 1.0), 0.0);
        v.send(rp::ControlSample { tick: 11, pitch: -1.0, vessel: 5, ..Default::default() });
        let free = v.predict_tick(5, 12, mu).expect("predicted with SAS off");
        assert!(free.angular_velocity.x < 0.0, "the sample sent turned it: {:?}", free.angular_velocity);
        v.sas.insert(5, true);
        assert!(v.predict_tick(5, 12, mu).is_none(), "SAS on, the stick crossing zero");
        assert!(v.playout(5, 0.21).is_some());
        // Issue #222: an actuator's supply limiting it.
        let mut v = Viewer::default();
        let mut s = flown(false, 1.0);
        s.response.as_mut().unwrap().supply_limited = true;
        v.observe(s, 0.0);
        assert!(v.predict_tick(5, 12, mu).is_none(), "supply-limited");
    }

    /// The prediction's clock is trimmed by at most 2 %, so after a change
    /// of lead it can stand behind the newest snapshot: the vessel is then
    /// where the snapshots have it at that time, not where the newest does.
    #[test]
    fn a_prediction_clock_behind_the_snapshots_draws_the_vessel_where_it_was() {
        let mut v = Viewer::default();
        for tick in 10..=13u64 {
            let mut s = flown(false, 0.0);
            (s.tick, s.server_time, s.ut) = (tick, tick as f64 * DT, tick as f64 * DT);
            s.vessels[0].position = Some(rp::Vec3d { x: 700_000.0, y: 2200.0 * tick as f64 * DT, z: 0.0 });
            v.observe(s, tick as f64 * DT);
        }
        for tick in [11.3, 12.9, 13.0] {
            let p = v.predict_at(5, tick * DT, 3.5316e12).expect("drawn");
            assert!((p.position.y - 2200.0 * tick * DT).abs() < 1e-3, "at tick {tick}: {} m off", p.position.y - 2200.0 * tick * DT);
        }
    }

    /// The interpolated velocity is the interpolated position's rate: for a
    /// constant acceleration, the true velocity at every fraction.
    #[test]
    fn an_interpolated_velocity_is_the_positions_rate() {
        let (p0, v0, a, h) = (V3::new(1.0, 2.0, 3.0), V3::new(10.0, -5.0, 2.0), V3::new(0.0, -9.8, 1.0), 0.02);
        let at = |t: f64| p0 + v0 * t + a * (0.5 * t * t);
        for s in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let v = hermite_velocity(p0, v0, at(h), v0 + a * h, h, s);
            assert!((v - (v0 + a * (s * h))).length() < 1e-9, "{s}: {v:?}");
        }
    }

    /// Architecture §6: across a pause the server sends nothing and its time
    /// stands. After it the tags and the prediction's clock are again a
    /// lead ahead of the server, not a pause's length further, and the
    /// samples sent during it are gone.
    #[test]
    fn a_pause_restarts_the_clocks() {
        let snap = |tick: u64| rp::Snapshot { tick, server_time: tick as f64 * DT, epoch: 1, warp_rate: 1.0, ..Default::default() };
        let mut v = Viewer::default();
        // Arrivals 30 ms after they were made, for 2 s.
        for tick in 1..=100u64 {
            v.observe(snap(tick), tick as f64 * DT + 0.03);
        }
        let ahead = |v: &Viewer, wall: f64, tick: u64| v.tag(wall).unwrap() as f64 - tick as f64;
        let before = ahead(&v, 100.0 * DT + 0.03, 100);
        v.send(rp::ControlSample { tick: 150, pitch: 1.0, ..Default::default() });
        // Paused 5 s by someone else, then the clock runs on from tick
        // 101: a second of arrivals later, the clocks have restarted.
        for tick in 101..=160u64 {
            v.observe(snap(tick), tick as f64 * DT + 5.03);
        }
        let after = ahead(&v, 160.0 * DT + 5.03, 160);
        assert_eq!(v.restarts, 1);
        assert!((after - before).abs() <= 1.0, "tags {before} ticks ahead before the pause, {after} after");
        assert!(v.sent.is_empty(), "a sample from the pause kept");
        // Snapshots held up half a second on the way, the rest coming in a
        // burst behind them, restart nothing.
        for tick in 161..=185u64 {
            v.observe(snap(tick), 185.0 * DT + 5.53);
        }
        for tick in 186..=300u64 {
            v.observe(snap(tick), tick as f64 * DT + 5.03);
        }
        assert_eq!(v.restarts, 1);
        // The client that resumes the clock restarts it itself.
        v.send(rp::ControlSample { tick: 400, pitch: 1.0, ..Default::default() });
        v.restart();
        assert!(v.baseline().is_none() && v.sent.is_empty());
        v.observe(snap(301), 301.0 * DT + 9.03);
        let resumed = ahead(&v, 301.0 * DT + 9.03, 301);
        assert!((resumed - before).abs() <= 1.0, "tags {before} ticks ahead before, {resumed} after a resume");
        // Resumed after a pause shorter than the clock's snap: the playout
        // is not left a pause's length ahead of the stream.
        let mut wall = 301.0 * DT + 9.03;
        v.clocks(wall);
        v.restart();
        wall += 0.2;
        v.observe(snap(302), wall);
        let (tau, _) = v.clocks(wall).unwrap();
        assert!(tau <= 302.0 * DT, "played out at {tau}, past the newest snapshot at {}", 302.0 * DT);
    }

    /// Architecture §6: at physics warp the server runs more ticks a second
    /// (each one step of UT), so its time passes at the rate times the
    /// wall. A second at real time, then 4x: the clock follows the new pace
    /// after one restart, not by snapping again and again; a pose drawn is
    /// where the vessel is at its server time; tags stay a lead ahead.
    #[test]
    fn physics_warp_runs_the_clock_at_the_servers_pace() {
        // A vessel moving 100 m per UT second; UT is server time at and
        // below physics warp.
        let snap = |tick: u64, rate: f64| rp::Snapshot {
            tick,
            server_time: tick as f64 * DT,
            ut: tick as f64 * DT,
            epoch: 1,
            warp_rate: rate,
            vessels: vec![rp::VesselMotion {
                vessel: 1,
                structure_revision: 1,
                position: Some(rp::Vec3d { x: 100.0 * tick as f64 * DT, y: 7e5, z: 0.0 }),
                velocity: Some(rp::Vec3d { x: 100.0, y: 0.0, z: 0.0 }),
                rotation: Some(rp::Quatd { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut v = Viewer::default();
        let (mut wall, mut tick, mut tick_wall) = (10.0, 0u64, 10.0);
        let mut snapped_at_warp = None;
        let (mut worst, mut frames) = (0.0f64, 0);
        for _ in 0..360 {
            wall += 1.0 / 60.0;
            let rate = if wall >= 11.0 { 4.0 } else { 1.0 };
            let mut got = Vec::new();
            while tick_wall + DT / rate <= wall {
                tick_wall += DT / rate;
                tick += 1;
                got.push((snap(tick, rate), tick_wall + 0.003));
            }
            let drawn = v.frame(wall, got, &[(1, false, 0.0)]);
            if wall < 12.0 {
                continue;
            }
            let d = drawn.get(&1).expect("drawn");
            let play = v.play_offset.unwrap();
            snapped_at_warp.get_or_insert(play);
            assert_eq!(d.mode, Mode::Interpolated, "at {wall}");
            worst = worst.max((d.pose.position.x - 100.0 * d.tau).abs());
            frames += 1;
            let ahead = v.tag(wall).unwrap() as f64 * DT - v.paced(wall) - v.baseline().unwrap();
            assert!((0.0..0.2).contains(&ahead), "a tag {ahead} s past the baseline");
        }
        assert_eq!(v.pace_changes, 1);
        assert!(frames > 200 && worst < 1e-6, "a pose {worst} m off where the vessel is at its time");
    }
}
