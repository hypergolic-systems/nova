//! World-level communications network (specs/design/comms.md, COMM-1..COMM-18).
//!
//! Connects ground stations and vessels carrying at least one antenna over a
//! sparse relay-aware directed graph:
//!
//! - Every antenna has a *relay mode* (off by default at launch, COMM-4).
//! - Intermediate relay hops may only transmit through deployed, untripped
//!   antennas with relay mode on (or ground stations, COMM-9). Non-relay
//!   vessels are endpoints only (originating or receiving), never relays.
//! - Originating hops may transmit through any deployed, untripped antenna on
//!   the source vessel (COMM-6, COMM-9). Active outgoing flows set
//!   `Part::antenna_originating` so the vessel's local electrical simulation
//!   draws that antenna's full `tx_power_w` (COMM-6, COMM-8).
//! - Bandwidth sharing across active Packet and Broadcast/Receive jobs uses
//!   standalone lexicographic max-min fair water-filling (COMM-13..COMM-15)
//!   without ever coupling vessels into one `nova-solver` resource group
//!   (COMM-8).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};

use nova_sim::comms::allocator::{allocate, AllocEdge, AllocFlow};
use nova_sim::comms::link_horizon;
use nova_sim::comms::occluder_set::occluder_set;
use nova_sim::comms::occlusion::is_blocked;
use nova_sim::comms::parameters::{BUCKET_COUNT, MAX_HORIZON_SECONDS, NOISE_FLOOR, PRESCREEN_SAMPLES};
use nova_sim::comms::rate_buckets::{bucket_index, quantize};
use nova_sim::math::Vec3d;
use nova_sim::{BodyId, Ephemeris};

use crate::catalog::Catalog;
use crate::trajectory;
use crate::world::{self, PartId, Vessel, VesselId, World};

/// Stable endpoint identifier in the communications graph (COMM-1).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EndpointId {
    Ground(u32),
    Vessel(VesselId),
}

/// Static radio parameters of one antenna (COMM-2).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AntennaSpec {
    pub tx_power_w: f64,
    pub gain: f64,
    pub max_rate_bps: f64,
    pub ref_distance_m: f64,
}

impl AntennaSpec {
    /// Reference SNR at `ref_distance_m` with an identical partner (COMM-10).
    pub fn ref_snr(&self) -> f64 {
        if !(self.ref_distance_m > 0.0) {
            return 0.0;
        }
        self.tx_power_w * self.gain * self.gain / (self.ref_distance_m * self.ref_distance_m * NOISE_FLOOR)
    }

    /// SNR required to reach bucket 1 (minimum usable rate) against this
    /// antenna's reference SNR.
    pub fn snr_floor(&self) -> f64 {
        let snr_ref = self.ref_snr();
        if !(snr_ref > 0.0) {
            return 0.0;
        }
        (1.0 + snr_ref).powf(1.0 / f64::from(BUCKET_COUNT)) - 1.0
    }
}

/// A ground station mounted on a celestial body's surface (COMM-1).
/// `latitude` and `longitude` are in radians (matching `catalog::LaunchSite`).
#[derive(Clone, Debug, PartialEq)]
pub struct GroundStation {
    pub id: u32,
    pub name: String,
    pub body: u32,
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: f64,
    pub antennas: Vec<AntennaSpec>,
}

impl GroundStation {
    /// Build the default home station (KSC) from the catalogue's LaunchPad
    /// site, falling back to stock Kerbin coordinates if no LaunchPad site was
    /// reported.
    pub fn ksc_from_catalog(catalog: &Catalog, bodies: &Ephemeris) -> Option<GroundStation> {
        let (body, latitude, longitude, altitude) = if let Some(site) = catalog.site("LaunchPad") {
            (site.body, site.latitude, site.longitude, site.altitude)
        } else {
            let kerbin = bodies
                .bodies()
                .iter()
                .find(|b| b.name.eq_ignore_ascii_case("Kerbin"))
                .or_else(|| bodies.bodies().iter().find(|b| b.parent.is_some()))
                .or_else(|| bodies.bodies().first())?;
            (kerbin.id.0, (-0.0972_f64).to_radians(), (-74.5577_f64).to_radians(), 75.0)
        };
        Some(GroundStation {
            id: 0,
            name: "KSC".to_string(),
            body,
            latitude,
            longitude,
            altitude,
            antennas: vec![AntennaSpec {
                tx_power_w: 1.0e9,
                gain: 1.0e3,
                max_rate_bps: 1.0e9,
                ref_distance_m: 1.0e10,
            }],
        })
    }

    /// Position in the root inertial frame at `ut`, matching
    /// `world::launch_site` (+Z spin axis).
    pub fn position_at(&self, bodies: &Ephemeris, ut: f64) -> [f64; 3] {
        let Some(b) = trajectory::body(bodies, self.body) else {
            return [0.0; 3];
        };
        let theta = world::meridian(b, ut) + self.longitude;
        let lat = self.latitude;
        let r = b.radius + self.altitude;
        let local = [r * lat.cos() * theta.cos(), r * lat.cos() * theta.sin(), r * lat.sin()];
        let body_pos = trajectory::body_position_absolute(bodies, self.body, ut);
        [body_pos[0] + local[0], body_pos[1] + local[1], body_pos[2] + local[2]]
    }
}

/// Unique identifier for a submitted communications job (COMM-13).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JobId(pub u64);

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum JobStatus {
    Active,
    Completed,
    Cancelled,
}

/// Traffic job on the communications network (COMM-13).
#[derive(Clone, Debug, PartialEq)]
pub enum CommsJob {
    Packet {
        id: JobId,
        source: EndpointId,
        dest: EndpointId,
        total_bytes: u64,
        delivered_bytes: u64,
        allocated_rate_bps: f64,
        status: JobStatus,
    },
    Broadcast {
        id: JobId,
        source: EndpointId,
        topic: String,
        target_rate_bps: f64,
        allocated_rate_bps: f64,
        bytes_sent: u64,
        status: JobStatus,
    },
    Receive {
        id: JobId,
        receiver: EndpointId,
        topic: String,
        max_rate_bps: f64,
        allocated_rate_bps: f64,
        bytes_received: u64,
        status: JobStatus,
    },
}

impl CommsJob {
    pub fn packet(source: EndpointId, dest: EndpointId, total_bytes: u64) -> Self {
        CommsJob::Packet {
            id: JobId(0),
            source,
            dest,
            total_bytes,
            delivered_bytes: 0,
            allocated_rate_bps: 0.0,
            status: JobStatus::Active,
        }
    }

    pub fn broadcast(source: EndpointId, topic: impl Into<String>, target_rate_bps: f64) -> Self {
        CommsJob::Broadcast {
            id: JobId(0),
            source,
            topic: topic.into(),
            target_rate_bps,
            allocated_rate_bps: 0.0,
            bytes_sent: 0,
            status: JobStatus::Active,
        }
    }

    pub fn receive(receiver: EndpointId, topic: impl Into<String>, max_rate_bps: f64) -> Self {
        CommsJob::Receive {
            id: JobId(0),
            receiver,
            topic: topic.into(),
            max_rate_bps,
            allocated_rate_bps: 0.0,
            bytes_received: 0,
            status: JobStatus::Active,
        }
    }

    pub fn id(&self) -> JobId {
        match *self {
            CommsJob::Packet { id, .. } | CommsJob::Broadcast { id, .. } | CommsJob::Receive { id, .. } => id,
        }
    }

    pub fn status(&self) -> JobStatus {
        match *self {
            CommsJob::Packet { status, .. } | CommsJob::Broadcast { status, .. } | CommsJob::Receive { status, .. } => status,
        }
    }

    pub fn allocated_rate_bps(&self) -> f64 {
        match *self {
            CommsJob::Packet { allocated_rate_bps, .. }
            | CommsJob::Broadcast { allocated_rate_bps, .. }
            | CommsJob::Receive { allocated_rate_bps, .. } => allocated_rate_bps,
        }
    }

    fn set_id(&mut self, new_id: JobId) {
        match self {
            CommsJob::Packet { id, .. } | CommsJob::Broadcast { id, .. } | CommsJob::Receive { id, .. } => *id = new_id,
        }
    }

    fn reset_rate(&mut self) {
        match self {
            CommsJob::Packet { allocated_rate_bps, .. }
            | CommsJob::Broadcast { allocated_rate_bps, .. }
            | CommsJob::Receive { allocated_rate_bps, .. } => *allocated_rate_bps = 0.0,
        }
    }
}

/// Path-to-home telemetry summary for one vessel (COMM-16).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkSummary {
    pub has_path: bool,
    pub peer_label: String,
    pub link_rate_bps: f64,
    pub link_max_rate_bps: f64,
    pub link_snr: f64,
    pub link_snr_floor: f64,
    pub bottleneck_bps: f64,
    pub slowest_hop: String,
    pub direct_snr: f64,
    pub direct_rate_bps: f64,
    pub direct_max_rate_bps: f64,
}

impl LinkSummary {
    /// Whether two summaries are close enough that no UI update is needed.
    pub fn same_as(&self, other: &Self) -> bool {
        let close = |a: f64, b: f64| {
            if a == b {
                return true;
            }
            if !a.is_finite() || !b.is_finite() {
                return a.is_infinite() && b.is_infinite() && a.signum() == b.signum();
            }
            (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0)
        };
        self.has_path == other.has_path
            && self.peer_label == other.peer_label
            && self.slowest_hop == other.slowest_hop
            && close(self.link_rate_bps, other.link_rate_bps)
            && close(self.link_max_rate_bps, other.link_max_rate_bps)
            && close(self.link_snr, other.link_snr)
            && close(self.link_snr_floor, other.link_snr_floor)
            && close(self.bottleneck_bps, other.bottleneck_bps)
            && close(self.direct_snr, other.direct_snr)
            && close(self.direct_rate_bps, other.direct_rate_bps)
            && close(self.direct_max_rate_bps, other.direct_max_rate_bps)
    }
}

/// Result of one [`CommsNetwork::solve`] call, telling [`crate::core::Core`]
/// what changed on the world and topic channels.
#[derive(Clone, Debug, Default)]
pub struct CommsStep {
    /// Vessels whose `Part::antenna_originating` flag flipped (and had
    /// `Vessel::dirty = true` set), needing a local electrical re-sync.
    pub power_dirty: BTreeSet<VesselId>,
    /// Vessels whose `LinkSummary` or antenna originating state changed.
    pub comms_changed: BTreeSet<VesselId>,
}

/// Internal snapshot of one antenna on an endpoint during a solve.
#[derive(Copy, Clone, Debug)]
struct AntennaEntry {
    part: Option<PartId>,
    spec: AntennaSpec,
    deployed: bool,
    relay_mode: bool,
    tripped: bool,
}

impl AntennaEntry {
    fn can_rx(&self) -> bool {
        self.deployed
    }

    fn can_tx_originate(&self) -> bool {
        self.deployed && !self.tripped
    }

    fn can_tx_relay(&self) -> bool {
        self.deployed && !self.tripped && self.relay_mode
    }
}

/// Internal snapshot of an endpoint during a solve.
#[derive(Clone, Debug)]
struct EndpointSnap {
    id: EndpointId,
    name: String,
    primary_body: Option<BodyId>,
    is_ground: bool,
    is_predictable: bool,
    position: [f64; 3],
    antennas: Vec<AntennaEntry>,
    can_relay: bool,
}

/// Evaluated directed link from one endpoint to another.
#[derive(Copy, Clone, Debug)]
struct EvalLink {
    rate_bps: f64,
    max_ceiling_bps: f64,
    snr: f64,
    snr_floor: f64,
    tx_part: Option<PartId>,
}

impl Default for EvalLink {
    fn default() -> Self {
        Self {
            rate_bps: 0.0,
            max_ceiling_bps: 0.0,
            snr: 0.0,
            snr_floor: 0.0,
            tx_part: None,
        }
    }
}

/// Cached link sample for an off-rails vessel so reactive frame checks know
/// when motion crossed a bucket or occlusion boundary.
#[derive(Copy, Clone, Debug)]
struct OffRailsLink {
    from: EndpointId,
    to: EndpointId,
    relay_only: bool,
    rate_bps: f64,
}

/// World-level communications network owned by [`crate::core::Core`].
#[derive(Clone, Debug, Default)]
pub struct CommsNetwork {
    ground_stations: Vec<GroundStation>,
    next_ground_id: u32,
    home: Option<EndpointId>,
    jobs: Vec<CommsJob>,
    next_job_id: u64,
    summaries: BTreeMap<VesselId, LinkSummary>,
    solved_ut: Option<f64>,
    next_event_ut: f64,
    dirty: bool,
    /// Per-directed-link cached horizon UT, keyed by `(from, to, relay_only)`.
    horizon_cache: HashMap<(EndpointId, EndpointId, bool), f64>,
    /// Per-unordered-pair cached occluder set.
    occluder_cache: HashMap<(EndpointId, EndpointId), Vec<BodyId>>,
    /// Links involving off-rails vessels from the last solve, for reactive
    /// bucket/occlusion crossing checks on frames.
    off_rails_links: Vec<OffRailsLink>,
}

impl CommsNetwork {
    pub fn new(catalog: &Catalog, bodies: &Ephemeris) -> Self {
        let mut net = Self { next_event_ut: f64::INFINITY, dirty: true, ..Default::default() };
        net.reconfigure_ground(catalog, bodies);
        net
    }

    /// Reset network state on a new world / load / revert, keeping KSC.
    pub fn reset(&mut self, catalog: &Catalog, bodies: &Ephemeris) {
        self.jobs.clear();
        self.next_job_id = 0;
        self.summaries.clear();
        self.solved_ut = None;
        self.next_event_ut = f64::INFINITY;
        self.off_rails_links.clear();
        self.reconfigure_ground(catalog, bodies);
    }

    /// Rebuild default ground stations when the body table or launch sites
    /// change (e.g. after `ReportInstall`).
    pub fn reconfigure_ground(&mut self, catalog: &Catalog, bodies: &Ephemeris) {
        self.ground_stations.clear();
        self.next_ground_id = 0;
        self.home = None;
        if let Some(ksc) = GroundStation::ksc_from_catalog(catalog, bodies) {
            let id = self.add_ground_station(ksc);
            self.home = Some(id);
        }
        self.invalidate();
    }

    pub fn add_ground_station(&mut self, mut station: GroundStation) -> EndpointId {
        let id = self.next_ground_id;
        self.next_ground_id += 1;
        station.id = id;
        self.ground_stations.push(station);
        self.invalidate();
        EndpointId::Ground(id)
    }

    pub fn set_home(&mut self, id: EndpointId) {
        self.home = Some(id);
        self.invalidate();
    }

    pub fn home(&self) -> Option<EndpointId> {
        self.home
    }

    pub fn ground_stations(&self) -> &[GroundStation] {
        &self.ground_stations
    }

    pub fn submit(&mut self, mut job: CommsJob) -> JobId {
        self.next_job_id += 1;
        let id = JobId(self.next_job_id);
        job.set_id(id);
        self.jobs.push(job);
        self.dirty = true;
        id
    }

    /// Cancel an active job. It leaves the network at once: nothing reads a
    /// cancelled job, and a job that churns (a console's store flipping
    /// between filling and full) would otherwise pile up for the life of a
    /// timeline. Ids are never reused, so `job(id)` is then `None`.
    pub fn cancel(&mut self, id: JobId) -> bool {
        let Some(i) = self.jobs.iter().position(|j| j.id() == id) else {
            return false;
        };
        if self.jobs[i].status() != JobStatus::Active {
            return false;
        }
        self.jobs.remove(i);
        self.dirty = true;
        true
    }

    /// Change an active broadcast's target rate or an active receive job's
    /// cap in place, for a re-solve; packets have no rate to set. Whether
    /// the job was there to change.
    pub fn set_rate(&mut self, id: JobId, rate_bps: f64) -> bool {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id() == id) else {
            return false;
        };
        if job.status() != JobStatus::Active {
            return false;
        }
        let slot = match job {
            CommsJob::Broadcast { target_rate_bps, .. } => target_rate_bps,
            CommsJob::Receive { max_rate_bps, .. } => max_rate_bps,
            CommsJob::Packet { .. } => return false,
        };
        if *slot != rate_bps {
            *slot = rate_bps;
            self.dirty = true;
        }
        true
    }

    pub fn jobs(&self) -> &[CommsJob] {
        &self.jobs
    }

    pub fn job(&self, id: JobId) -> Option<&CommsJob> {
        self.jobs.iter().find(|j| j.id() == id)
    }

    pub fn summary(&self, vessel: VesselId) -> Option<&LinkSummary> {
        self.summaries.get(&vessel)
    }

    pub fn solved_ut(&self) -> Option<f64> {
        self.solved_ut
    }

    pub fn next_event_ut(&self) -> f64 {
        self.next_event_ut
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Mark the graph dirty and clear cached horizons and occluder sets.
    pub fn invalidate(&mut self) {
        self.dirty = true;
        self.horizon_cache.clear();
        self.occluder_cache.clear();
    }

    /// Drop summaries and cached entries for a vessel that was removed.
    pub fn forget_vessel(&mut self, vessel: VesselId) {
        self.summaries.remove(&vessel);
        self.invalidate();
    }

    /// Whether the network needs a solve at `ut`: dirty, never solved, past
    /// its scheduled event horizon, or an off-rails vessel in `bubble` has
    /// crossed a bucket/occlusion boundary.
    pub fn needs_solve_at(
        &self,
        world: &World,
        bodies: &Ephemeris,
        ut: f64,
        bubble: &BTreeSet<VesselId>,
    ) -> bool {
        if self.dirty || self.solved_ut.is_none() || ut >= self.next_event_ut {
            return true;
        }
        if self.off_rails_links.is_empty() || bubble.is_empty() {
            return false;
        }
        for link in &self.off_rails_links {
            let touches_bubble = match (link.from, link.to) {
                (EndpointId::Vessel(v), _) if bubble.contains(&v) => true,
                (_, EndpointId::Vessel(v)) if bubble.contains(&v) => true,
                _ => false,
            };
            if !touches_bubble {
                continue;
            }
            let Some(from_snap) = self.snapshot_endpoint(link.from, world, bodies, ut) else {
                return true;
            };
            let Some(to_snap) = self.snapshot_endpoint(link.to, world, bodies, ut) else {
                return true;
            };
            let occluders = occluder_set(from_snap.primary_body, to_snap.primary_body, bodies);
            let eval = eval_directed_link(&from_snap, &to_snap, link.relay_only, &occluders, bodies, ut);
            if (eval.rate_bps - link.rate_bps).abs() > 1e-6 {
                return true;
            }
        }
        false
    }

    /// Integrate active jobs to `ut`, rebuild the relay-aware graph, update
    /// path-to-home summaries, allocate job flows via water-filling, sync
    /// `Part::antenna_originating` onto `world`, and refresh event horizons.
    pub fn solve(&mut self, world: &mut World, bodies: &Ephemeris, ut: f64) -> CommsStep {
        // 1. Integrate active jobs across elapsed time since last solve.
        if let Some(prev_ut) = self.solved_ut {
            let dt = ut - prev_ut;
            if dt > 0.0 {
                integrate_jobs(&mut self.jobs, dt);
            }
        }

        // 2. Snapshot all endpoints (ground stations + vessels with antennas).
        let endpoints = self.build_snapshots(world, bodies, ut);
        let id_to_idx: HashMap<EndpointId, usize> = endpoints.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
        let relay_indices: Vec<usize> = endpoints.iter().enumerate().filter(|(_, e)| e.can_relay).map(|(i, _)| i).collect();

        // Track every directed (from_idx, to_idx, relay_only, eval) evaluated
        // during this solve so we compute horizons for all relevant links.
        let mut evaluated_links: HashMap<(usize, usize, bool), EvalLink> = HashMap::new();
        let mut get_link = |from_i: usize,
                            to_i: usize,
                            relay_only: bool,
                            occluder_cache: &mut HashMap<(EndpointId, EndpointId), Vec<BodyId>>|
         -> EvalLink {
            if let Some(&cached) = evaluated_links.get(&(from_i, to_i, relay_only)) {
                return cached;
            }
            let from = &endpoints[from_i];
            let to = &endpoints[to_i];
            let occluders = lookup_occluder_set(from, to, bodies, occluder_cache);
            let eval = eval_directed_link(from, to, relay_only, occluders, bodies, ut);
            evaluated_links.insert((from_i, to_i, relay_only), eval);
            eval
        };

        // 3. Build relay core graph and reverse max-bottleneck tree to home.
        let mut relay_adj_rev: HashMap<usize, Vec<(usize, EvalLink)>> = HashMap::new();
        for &ri in &relay_indices {
            for &rj in &relay_indices {
                if ri == rj {
                    continue;
                }
                let eval = get_link(ri, rj, true, &mut self.occluder_cache);
                if eval.rate_bps > 0.0 {
                    relay_adj_rev.entry(rj).or_default().push((ri, eval));
                }
            }
        }

        let home_idx = self.home.and_then(|h| id_to_idx.get(&h).copied());
        // best_to_home[r] = (bottleneck_bps, slowest_hop_label) from relay r to home.
        let best_to_home = home_idx
            .map(|h| reverse_bottleneck_to_home(h, &endpoints, &relay_adj_rev))
            .unwrap_or_default();

        // 4. Compute path-to-home summaries for every vessel with antennas (COMM-16).
        let mut step = CommsStep::default();
        let mut live_vessels = BTreeSet::new();
        for (vi, ep) in endpoints.iter().enumerate() {
            let EndpointId::Vessel(vessel_id) = ep.id else {
                continue;
            };
            live_vessels.insert(vessel_id);
            let summary = if let Some(h_idx) = home_idx {
                let home_name = &endpoints[h_idx].name;
                let direct = get_link(vi, h_idx, false, &mut self.occluder_cache);

                // Candidate first hops: every relay endpoint (which includes
                // home itself, and skips self if this vessel is a relay).
                let mut best_choice: Option<(f64, bool, usize, EvalLink, String)> = None;
                for &r_idx in &relay_indices {
                    if r_idx == vi {
                        continue;
                    }
                    let Some(&(tail_bn, ref tail_hop)) = best_to_home.get(&r_idx) else {
                        continue;
                    };
                    let first = get_link(vi, r_idx, false, &mut self.occluder_cache);
                    if !(first.rate_bps > 0.0) {
                        continue;
                    }
                    let is_direct = r_idx == h_idx;
                    let path_bn = first.rate_bps.min(tail_bn);
                    let slowest_hop = if is_direct || first.rate_bps <= tail_bn {
                        format!("{} → {}", ep.name, endpoints[r_idx].name)
                    } else {
                        tail_hop.clone()
                    };
                    let better = match &best_choice {
                        None => true,
                        Some((best_bn, best_direct, best_r, best_first, _)) => {
                            if (path_bn - *best_bn).abs() > 1e-9 {
                                path_bn > *best_bn
                            } else if is_direct != *best_direct {
                                is_direct
                            } else if (first.rate_bps - best_first.rate_bps).abs() > 1e-9 {
                                first.rate_bps > best_first.rate_bps
                            } else if (first.snr - best_first.snr).abs() > 1e-9 {
                                first.snr > best_first.snr
                            } else {
                                endpoints[r_idx].id < endpoints[*best_r].id
                            }
                        }
                    };
                    if better {
                        best_choice = Some((path_bn, is_direct, r_idx, first, slowest_hop));
                    }
                }

                if let Some((bottleneck_bps, is_direct, first_idx, first, slowest_hop)) = best_choice {
                    let peer_label = if is_direct {
                        home_name.clone()
                    } else {
                        format!("{home_name} (via {})", endpoints[first_idx].name)
                    };
                    LinkSummary {
                        has_path: true,
                        peer_label,
                        link_rate_bps: first.rate_bps,
                        link_max_rate_bps: first.max_ceiling_bps,
                        link_snr: first.snr,
                        link_snr_floor: first.snr_floor,
                        bottleneck_bps,
                        slowest_hop,
                        direct_snr: direct.snr,
                        direct_rate_bps: direct.rate_bps,
                        direct_max_rate_bps: direct.max_ceiling_bps,
                    }
                } else {
                    LinkSummary {
                        has_path: false,
                        peer_label: String::new(),
                        link_rate_bps: direct.rate_bps,
                        link_max_rate_bps: direct.max_ceiling_bps,
                        link_snr: direct.snr,
                        link_snr_floor: direct.snr_floor,
                        bottleneck_bps: 0.0,
                        slowest_hop: String::new(),
                        direct_snr: direct.snr,
                        direct_rate_bps: direct.rate_bps,
                        direct_max_rate_bps: direct.max_ceiling_bps,
                    }
                }
            } else {
                LinkSummary::default()
            };

            let changed = self.summaries.get(&vessel_id).is_none_or(|prev| !prev.same_as(&summary));
            if changed {
                self.summaries.insert(vessel_id, summary);
                step.comms_changed.insert(vessel_id);
            }
        }
        // Drop summaries for vessels that no longer exist or have no antennas.
        let stale_vessels: Vec<VesselId> =
            self.summaries.keys().copied().filter(|id| !live_vessels.contains(id)).collect();
        for id in stale_vessels {
            self.summaries.remove(&id);
            step.comms_changed.insert(id);
        }

        // 5. Route and water-fill allocate active jobs (COMM-13..COMM-15).
        let originating_parts = allocate_active_jobs(
            &mut self.jobs,
            &endpoints,
            &id_to_idx,
            &relay_indices,
            &mut |u, v, relay_only| get_link(u, v, relay_only, &mut self.occluder_cache),
        );

        // 6. Sync originating power flags onto world parts (COMM-6).
        for v in world.vessels.values_mut() {
            let active_parts = originating_parts.get(&v.id);
            let mut vessel_changed = false;
            for p in &mut v.parts {
                if !p.has_antenna() {
                    continue;
                }
                let now_orig = active_parts.is_some_and(|set| set.contains(&p.id));
                if p.antenna_originating != now_orig {
                    p.antenna_originating = now_orig;
                    vessel_changed = true;
                }
            }
            if vessel_changed {
                v.dirty = true;
                step.power_dirty.insert(v.id);
                step.comms_changed.insert(v.id);
            }
        }

        // 7. Compute next discrete event horizon (packet completion + link
        //    bucket/occlusion crossings) and record off-rails links.
        let mut next_ut = f64::INFINITY;
        for job in &self.jobs {
            if job.status() != JobStatus::Active {
                continue;
            }
            if let CommsJob::Packet { total_bytes, delivered_bytes, allocated_rate_bps, .. } = job {
                if *allocated_rate_bps > 0.0 {
                    let remaining = total_bytes.saturating_sub(*delivered_bytes) as f64;
                    let finish_ut = ut + remaining / *allocated_rate_bps;
                    if finish_ut < next_ut {
                        next_ut = finish_ut;
                    }
                }
            }
        }

        self.off_rails_links.clear();
        for (&(from_i, to_i, relay_only), &eval) in &evaluated_links {
            let from = &endpoints[from_i];
            let to = &endpoints[to_i];
            if !from.is_predictable || !to.is_predictable {
                self.off_rails_links.push(OffRailsLink {
                    from: from.id,
                    to: to.id,
                    relay_only,
                    rate_bps: eval.rate_bps,
                });
                continue;
            }
            let key = (from.id, to.id, relay_only);
            let link_next = match self.horizon_cache.get(&key).copied() {
                Some(cached) if cached > ut => cached,
                _ => {
                    let occluders = lookup_occluder_set(from, to, bodies, &mut self.occluder_cache).to_vec();
                    let computed = self.compute_link_horizon(from, to, relay_only, &occluders, world, bodies, ut);
                    self.horizon_cache.insert(key, computed);
                    computed
                }
            };
            if link_next < next_ut {
                next_ut = link_next;
            }
        }

        self.solved_ut = Some(ut);
        self.next_event_ut = next_ut;
        self.dirty = false;
        step
    }

    fn build_snapshots(&self, world: &World, bodies: &Ephemeris, ut: f64) -> Vec<EndpointSnap> {
        let mut out = Vec::with_capacity(self.ground_stations.len() + world.vessels.len());
        for gs in &self.ground_stations {
            let antennas: Vec<AntennaEntry> = gs
                .antennas
                .iter()
                .map(|&spec| AntennaEntry { part: None, spec, deployed: true, relay_mode: true, tripped: false })
                .collect();
            let can_relay = !antennas.is_empty();
            out.push(EndpointSnap {
                id: EndpointId::Ground(gs.id),
                name: gs.name.clone(),
                primary_body: trajectory::body(bodies, gs.body).map(|b| b.id),
                is_ground: true,
                is_predictable: true,
                position: gs.position_at(bodies, ut),
                antennas,
                can_relay,
            });
        }
        for v in world.vessels.values() {
            if let Some(snap) = snapshot_vessel(v, bodies, ut) {
                out.push(snap);
            }
        }
        out
    }

    fn snapshot_endpoint(&self, id: EndpointId, world: &World, bodies: &Ephemeris, ut: f64) -> Option<EndpointSnap> {
        match id {
            EndpointId::Ground(gid) => {
                let gs = self.ground_stations.iter().find(|g| g.id == gid)?;
                let antennas: Vec<AntennaEntry> = gs
                    .antennas
                    .iter()
                    .map(|&spec| AntennaEntry { part: None, spec, deployed: true, relay_mode: true, tripped: false })
                    .collect();
                Some(EndpointSnap {
                    id,
                    name: gs.name.clone(),
                    primary_body: trajectory::body(bodies, gs.body).map(|b| b.id),
                    is_ground: true,
                    is_predictable: true,
                    position: gs.position_at(bodies, ut),
                    can_relay: !antennas.is_empty(),
                    antennas,
                })
            }
            EndpointId::Vessel(vid) => snapshot_vessel(world.vessels.get(&vid)?, bodies, ut),
        }
    }

    fn endpoint_position_at(&self, id: EndpointId, world: &World, bodies: &Ephemeris, ut: f64) -> [f64; 3] {
        match id {
            EndpointId::Ground(gid) => self
                .ground_stations
                .iter()
                .find(|g| g.id == gid)
                .map_or([0.0; 3], |gs| gs.position_at(bodies, ut)),
            EndpointId::Vessel(vid) => world
                .vessels
                .get(&vid)
                .map_or([0.0; 3], |v| vessel_position_absolute(v, bodies, ut)),
        }
    }

    fn compute_link_horizon(
        &self,
        from: &EndpointSnap,
        to: &EndpointSnap,
        relay_only: bool,
        occluders: &[BodyId],
        world: &World,
        bodies: &Ephemeris,
        ut: f64,
    ) -> f64 {
        let max_ceiling = link_max_ceiling(from, to, relay_only);
        if !(max_ceiling > 0.0) {
            return ut + MAX_HORIZON_SECONDS;
        }
        let r_max = max_useful_range(from, to, relay_only);
        if !(r_max > 0.0) {
            return ut + MAX_HORIZON_SECONDS;
        }

        // Coarse distance prescreen: if always out of range across the window,
        // no bucket transition or meaningful occlusion change can happen.
        let mut always_out = true;
        for i in 0..=PRESCREEN_SAMPLES {
            let t = ut + MAX_HORIZON_SECONDS * (f64::from(i) / f64::from(PRESCREEN_SAMPLES));
            let pa = self.endpoint_position_at(from.id, world, bodies, t);
            let pb = self.endpoint_position_at(to.id, world, bodies, t);
            if dist3(pa, pb) <= r_max {
                always_out = false;
                break;
            }
        }
        if always_out {
            return ut + MAX_HORIZON_SECONDS;
        }

        let bucket_at = |t: f64| -> i32 {
            let pa = self.endpoint_position_at(from.id, world, bodies, t);
            let pb = self.endpoint_position_at(to.id, world, bodies, t);
            let d = dist3(pa, pb);
            let (_, rate, _, _) = best_pair(from, to, relay_only, d);
            bucket_index(rate, max_ceiling)
        };
        let bucket_horizon = link_horizon::next_discrete_change(ut, bucket_at);

        let occlusion_horizon = if occluders.is_empty() {
            f64::INFINITY
        } else {
            let block_at = |t: f64| -> i32 {
                let pa = to_vec3(self.endpoint_position_at(from.id, world, bodies, t));
                let pb = to_vec3(self.endpoint_position_at(to.id, world, bodies, t));
                for &bid in occluders {
                    let centre = to_vec3(trajectory::body_position_absolute(bodies, bid.0, t));
                    let radius = bodies.body(bid).radius;
                    if is_blocked(pa, pb, centre, radius) {
                        return 1;
                    }
                }
                0
            };
            link_horizon::next_discrete_change(ut, block_at)
        };

        bucket_horizon.min(occlusion_horizon)
    }
}

fn snapshot_vessel(v: &Vessel, bodies: &Ephemeris, ut: f64) -> Option<EndpointSnap> {
    let mut antennas = Vec::new();
    for p in &v.parts {
        let Some(def) = p.def().and_then(|d| d.antenna.as_ref()) else {
            continue;
        };
        antennas.push(AntennaEntry {
            part: Some(p.id),
            spec: AntennaSpec {
                tx_power_w: def.tx_power_w,
                gain: def.gain,
                max_rate_bps: def.max_rate_bps,
                ref_distance_m: def.ref_distance_m,
            },
            deployed: p.antenna_deployed(),
            relay_mode: p.antenna_relay,
            tripped: p.antenna_tripped,
        });
    }
    if antennas.is_empty() {
        return None;
    }
    let can_relay = antennas.iter().any(AntennaEntry::can_tx_relay);
    let (body, local) = v.position_at(bodies, ut);
    let body_pos = trajectory::body_position_absolute(bodies, body, ut);
    let position = [body_pos[0] + local[0], body_pos[1] + local[1], body_pos[2] + local[2]];
    Some(EndpointSnap {
        id: EndpointId::Vessel(v.id),
        name: v.name.clone(),
        primary_body: trajectory::body(bodies, body).map(|b| b.id),
        is_ground: false,
        is_predictable: v.on_rails(),
        position,
        antennas,
        can_relay,
    })
}

fn vessel_position_absolute(v: &Vessel, bodies: &Ephemeris, ut: f64) -> [f64; 3] {
    let (body, local) = v.position_at(bodies, ut);
    let body_pos = trajectory::body_position_absolute(bodies, body, ut);
    [body_pos[0] + local[0], body_pos[1] + local[1], body_pos[2] + local[2]]
}

fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn to_vec3(v: [f64; 3]) -> Vec3d {
    Vec3d::new(v[0], v[1], v[2])
}

fn unordered_key(a: EndpointId, b: EndpointId) -> (EndpointId, EndpointId) {
    if a <= b { (a, b) } else { (b, a) }
}

fn lookup_occluder_set<'a>(
    a: &EndpointSnap,
    b: &EndpointSnap,
    bodies: &Ephemeris,
    cache: &'a mut HashMap<(EndpointId, EndpointId), Vec<BodyId>>,
) -> &'a [BodyId] {
    let key = unordered_key(a.id, b.id);
    cache
        .entry(key)
        .or_insert_with(|| occluder_set(a.primary_body, b.primary_body, bodies))
        .as_slice()
}

/// Hardware ceiling of a directed link over all eligible `(tx, rx)` pairs
/// (COMM-12).
fn link_max_ceiling(from: &EndpointSnap, to: &EndpointSnap, relay_only: bool) -> f64 {
    let mut best = 0.0_f64;
    for tx in &from.antennas {
        let ok = if relay_only && !from.is_ground { tx.can_tx_relay() } else { tx.can_tx_originate() };
        if !ok {
            continue;
        }
        for rx in &to.antennas {
            if !rx.can_rx() {
                continue;
            }
            let c = tx.spec.max_rate_bps.min(rx.spec.max_rate_bps);
            if c > best {
                best = c;
            }
        }
    }
    best
}

/// Best `(snr, continuous_rate, snr_floor, winning_tx_part)` over all eligible
/// `(tx, rx)` antenna pairs (COMM-9, COMM-10).
fn best_pair(from: &EndpointSnap, to: &EndpointSnap, relay_only: bool, distance: f64) -> (f64, f64, f64, Option<PartId>) {
    let mut best_rate = -1.0_f64;
    let mut best_snr = 0.0_f64;
    let mut best_floor = 0.0_f64;
    let mut best_tx: Option<PartId> = None;

    for tx in &from.antennas {
        let ok = if relay_only && !from.is_ground { tx.can_tx_relay() } else { tx.can_tx_originate() };
        if !ok {
            continue;
        }
        let snr_ref = tx.spec.ref_snr();
        let floor = tx.spec.snr_floor();
        for rx in &to.antennas {
            if !rx.can_rx() {
                continue;
            }
            let ceiling = tx.spec.max_rate_bps.min(rx.spec.max_rate_bps);
            let snr = if distance <= 0.0 {
                f64::INFINITY
            } else {
                tx.spec.tx_power_w * tx.spec.gain * rx.spec.gain / (distance * distance * NOISE_FLOOR)
            };
            let rate = if !(snr_ref > 0.0) || !(snr > 0.0) {
                0.0
            } else if snr.is_infinite() {
                ceiling
            } else {
                let factor = ((1.0 + snr).ln() / (1.0 + snr_ref).ln()).min(1.0);
                ceiling * factor.max(0.0)
            };
            let better = rate > best_rate + 1e-12
                || ((rate - best_rate).abs() <= 1e-12 && snr > best_snr)
                || (rate == best_rate && snr == best_snr && tx.part < best_tx);
            if better {
                best_rate = rate;
                best_snr = snr;
                best_floor = floor;
                best_tx = tx.part;
            }
        }
    }

    if best_rate < 0.0 {
        (0.0, 0.0, 0.0, None)
    } else {
        (best_snr, best_rate, best_floor, best_tx)
    }
}

/// Maximum distance at which any eligible `(tx, rx)` pair could reach bucket 1.
fn max_useful_range(from: &EndpointSnap, to: &EndpointSnap, relay_only: bool) -> f64 {
    let mut max_r2 = 0.0_f64;
    for tx in &from.antennas {
        let ok = if relay_only && !from.is_ground { tx.can_tx_relay() } else { tx.can_tx_originate() };
        if !ok {
            continue;
        }
        let floor = tx.spec.snr_floor();
        if !(floor > 0.0) {
            continue;
        }
        for rx in &to.antennas {
            if !rx.can_rx() {
                continue;
            }
            let r2 = tx.spec.tx_power_w * tx.spec.gain * rx.spec.gain / (NOISE_FLOOR * floor);
            if r2 > max_r2 {
                max_r2 = r2;
            }
        }
    }
    max_r2.sqrt()
}

fn eval_directed_link(
    from: &EndpointSnap,
    to: &EndpointSnap,
    relay_only: bool,
    occluders: &[BodyId],
    bodies: &Ephemeris,
    ut: f64,
) -> EvalLink {
    let max_ceiling = link_max_ceiling(from, to, relay_only);
    if !(max_ceiling > 0.0) {
        return EvalLink::default();
    }
    let distance = dist3(from.position, to.position);
    let (snr, cont_rate, snr_floor, tx_part) = best_pair(from, to, relay_only, distance);
    let quantised = quantize(cont_rate, max_ceiling);
    let pa = to_vec3(from.position);
    let pb = to_vec3(to.position);
    let blocked = occluders.iter().any(|&bid| {
        let centre = to_vec3(trajectory::body_position_absolute(bodies, bid.0, ut));
        let radius = bodies.body(bid).radius;
        is_blocked(pa, pb, centre, radius)
    });
    let rate_bps = if blocked { 0.0 } else { quantised };
    EvalLink { rate_bps, max_ceiling_bps: max_ceiling, snr, snr_floor, tx_part }
}

/// Max-heap entry ordered by rate descending, then node index ascending.
#[derive(Copy, Clone, Debug)]
struct BottleneckState {
    rate: f64,
    node: usize,
}

impl PartialEq for BottleneckState {
    fn eq(&self, other: &Self) -> bool {
        self.node == other.node && self.rate.to_bits() == other.rate.to_bits()
    }
}
impl Eq for BottleneckState {}
impl PartialOrd for BottleneckState {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for BottleneckState {
    fn cmp(&self, other: &Self) -> Ordering {
        self.rate.total_cmp(&other.rate).then_with(|| other.node.cmp(&self.node))
    }
}

/// Reverse max-bottleneck Dijkstra from `home_idx` over the relay core.
/// Returns `map[relay_idx] = (bottleneck_bps, slowest_hop_label)` for every
/// relay that can reach `home_idx` (including `home_idx` with `INFINITY`).
fn reverse_bottleneck_to_home(
    home_idx: usize,
    endpoints: &[EndpointSnap],
    relay_adj_rev: &HashMap<usize, Vec<(usize, EvalLink)>>,
) -> HashMap<usize, (f64, String)> {
    let mut best: HashMap<usize, (f64, String)> = HashMap::new();
    let mut heap = BinaryHeap::new();
    best.insert(home_idx, (f64::INFINITY, String::new()));
    heap.push(BottleneckState { rate: f64::INFINITY, node: home_idx });

    while let Some(BottleneckState { rate, node }) = heap.pop() {
        let current_best = best.get(&node).map_or(0.0, |(r, _)| *r);
        if rate < current_best {
            continue;
        }
        let current_hop = best[&node].1.clone();
        let Some(incoming) = relay_adj_rev.get(&node) else {
            continue;
        };
        for &(prev, eval) in incoming {
            let cand = rate.min(eval.rate_bps);
            if !(cand > 0.0) {
                continue;
            }
            let prev_best = best.get(&prev).map_or(0.0, |(r, _)| *r);
            if cand > prev_best {
                let hop_label = if eval.rate_bps <= rate || current_hop.is_empty() {
                    format!("{} → {}", endpoints[prev].name, endpoints[node].name)
                } else {
                    current_hop.clone()
                };
                best.insert(prev, (cand, hop_label));
                heap.push(BottleneckState { rate: cand, node: prev });
            }
        }
    }
    best
}

/// Forward max-bottleneck Dijkstra from `source` to `dest` where hop 0 uses
/// originating-eligible antennas (`relay_only = false`) and all subsequent
/// hops start at intermediate nodes in `relay_indices` using relay-eligible
/// antennas (`relay_only = true`, COMM-9, COMM-14).
fn find_max_bottleneck_path<F>(
    source: usize,
    dest: usize,
    relay_indices: &[usize],
    get_link: &mut F,
) -> Option<Vec<(usize, usize, bool, EvalLink)>>
where
    F: FnMut(usize, usize, bool) -> EvalLink,
{
    if source == dest {
        return None;
    }
    // Candidate neighbours from any node are all relays plus `dest`.
    let mut targets: Vec<usize> = relay_indices.to_vec();
    if !targets.contains(&dest) {
        targets.push(dest);
    }

    let mut best_rate: HashMap<usize, f64> = HashMap::new();
    let mut parent: HashMap<usize, (usize, bool, EvalLink)> = HashMap::new();
    let mut heap = BinaryHeap::new();

    best_rate.insert(source, f64::INFINITY);
    heap.push(BottleneckState { rate: f64::INFINITY, node: source });

    while let Some(BottleneckState { rate, node }) = heap.pop() {
        if node == dest {
            break;
        }
        if rate < best_rate.get(&node).copied().unwrap_or(0.0) {
            continue;
        }
        let is_origin = node == source;
        let relay_only = !is_origin;
        for &next in &targets {
            if next == node {
                continue;
            }
            let eval = get_link(node, next, relay_only);
            if !(eval.rate_bps > 0.0) {
                continue;
            }
            let cand = rate.min(eval.rate_bps);
            if cand > best_rate.get(&next).copied().unwrap_or(0.0) {
                best_rate.insert(next, cand);
                parent.insert(next, (node, relay_only, eval));
                heap.push(BottleneckState { rate: cand, node: next });
            }
        }
    }

    if !parent.contains_key(&dest) {
        return None;
    }
    let mut hops = Vec::new();
    let mut cur = dest;
    while cur != source {
        let &(prev, relay_only, eval) = parent.get(&cur)?;
        hops.push((prev, cur, relay_only, eval));
        cur = prev;
    }
    hops.reverse();
    Some(hops)
}

fn integrate_jobs(jobs: &mut [CommsJob], dt: f64) {
    for job in jobs {
        if job.status() != JobStatus::Active {
            continue;
        }
        let rate = job.allocated_rate_bps();
        if !(rate > 0.0) {
            continue;
        }
        let bytes = rate * dt;
        match job {
            CommsJob::Packet { total_bytes, delivered_bytes, allocated_rate_bps, status, .. } => {
                let remaining = total_bytes.saturating_sub(*delivered_bytes) as f64;
                let add = bytes.min(remaining).round() as u64;
                *delivered_bytes = delivered_bytes.saturating_add(add).min(*total_bytes);
                if *delivered_bytes >= *total_bytes {
                    *delivered_bytes = *total_bytes;
                    *status = JobStatus::Completed;
                    *allocated_rate_bps = 0.0;
                }
            }
            CommsJob::Broadcast { bytes_sent, .. } => {
                *bytes_sent = bytes_sent.saturating_add(bytes as u64);
            }
            CommsJob::Receive { bytes_received, .. } => {
                *bytes_received = bytes_received.saturating_add(bytes as u64);
            }
        }
    }
}

/// Route and water-fill all active jobs; returns the map of vessel ->
/// originating antenna parts carrying a positive allocated flow (COMM-6).
fn allocate_active_jobs<F>(
    jobs: &mut [CommsJob],
    endpoints: &[EndpointSnap],
    id_to_idx: &HashMap<EndpointId, usize>,
    relay_indices: &[usize],
    get_link: &mut F,
) -> BTreeMap<VesselId, BTreeSet<PartId>>
where
    F: FnMut(usize, usize, bool) -> EvalLink,
{
    for j in jobs.iter_mut() {
        if j.status() == JobStatus::Active {
            j.reset_rate();
        }
    }

    let mut alloc_edges: Vec<AllocEdge> = Vec::new();
    let mut alloc_flows: Vec<AllocFlow> = Vec::new();
    // Key real edges by `(from_idx, to_idx, winning_tx_part)` so originating
    // and relayed flows using the same transmitting antenna share its capacity,
    // while distinct antennas on the same vessel do not interfere.
    let mut edge_key_to_idx: HashMap<(usize, usize, Option<PartId>), usize> = HashMap::new();
    let mut broadcast_to_edge: HashMap<usize, usize> = HashMap::new();
    // First-hop `(from_endpoint, winning_tx_part)` per flow, for COMM-6.
    let mut flow_first_hop: Vec<(EndpointId, Option<PartId>)> = Vec::new();

    let mut get_edge = |u: usize, v: usize, eval: EvalLink, edges: &mut Vec<AllocEdge>| -> usize {
        let key = (u, v, eval.tx_part);
        if let Some(&idx) = edge_key_to_idx.get(&key) {
            return idx;
        }
        let idx = edges.len();
        edges.push(AllocEdge {
            capacity: eval.rate_bps,
            used: 0.0,
            backing_link: Some(idx),
            flow_indices: Vec::new(),
            saturated: false,
        });
        edge_key_to_idx.insert(key, idx);
        idx
    };

    // 1. Packet flows.
    for (ji, job) in jobs.iter().enumerate() {
        let CommsJob::Packet { source, dest, status: JobStatus::Active, .. } = *job else {
            continue;
        };
        let (Some(&src_i), Some(&dst_i)) = (id_to_idx.get(&source), id_to_idx.get(&dest)) else {
            continue;
        };
        let Some(hops) = find_max_bottleneck_path(src_i, dst_i, relay_indices, get_link) else {
            continue;
        };
        let first_tx = hops[0].3.tx_part;
        let mut edge_indices = Vec::with_capacity(hops.len());
        for (u, v, _, eval) in hops {
            edge_indices.push(get_edge(u, v, eval, &mut alloc_edges));
        }
        let flow_idx = alloc_flows.len();
        for &ei in &edge_indices {
            alloc_edges[ei].flow_indices.push(flow_idx);
        }
        alloc_flows.push(AllocFlow {
            job_index: Some(ji),
            broadcast_index: None,
            receive_index: None,
            ceiling: f64::INFINITY,
            edge_indices,
            rate: 0.0,
            saturated: false,
        });
        flow_first_hop.push((endpoints[src_i].id, first_tx));
    }

    // 2. Broadcast → Receive flows matched by topic.
    let active_broadcasts: Vec<usize> = jobs
        .iter()
        .enumerate()
        .filter_map(|(i, j)| matches!(j, CommsJob::Broadcast { status: JobStatus::Active, .. }).then_some(i))
        .collect();
    let active_receives: Vec<usize> = jobs
        .iter()
        .enumerate()
        .filter_map(|(i, j)| matches!(j, CommsJob::Receive { status: JobStatus::Active, .. }).then_some(i))
        .collect();

    for &bi in &active_broadcasts {
        for &ri in &active_receives {
            let CommsJob::Broadcast { source: b_src, topic: ref b_topic, target_rate_bps: b_target, .. } = jobs[bi] else {
                unreachable!()
            };
            let CommsJob::Receive { receiver: r_dst, topic: ref r_topic, max_rate_bps: r_max, .. } = jobs[ri] else {
                unreachable!()
            };
            if b_topic != r_topic {
                continue;
            }
            let (Some(&src_i), Some(&dst_i)) = (id_to_idx.get(&b_src), id_to_idx.get(&r_dst)) else {
                continue;
            };
            let Some(hops) = find_max_bottleneck_path(src_i, dst_i, relay_indices, get_link) else {
                continue;
            };
            let first_tx = hops[0].3.tx_part;
            let bcast_edge = *broadcast_to_edge.entry(bi).or_insert_with(|| {
                let idx = alloc_edges.len();
                alloc_edges.push(AllocEdge {
                    capacity: b_target,
                    used: 0.0,
                    backing_link: None,
                    flow_indices: Vec::new(),
                    saturated: false,
                });
                idx
            });
            let mut edge_indices = Vec::with_capacity(hops.len() + 1);
            edge_indices.push(bcast_edge);
            for (u, v, _, eval) in hops {
                edge_indices.push(get_edge(u, v, eval, &mut alloc_edges));
            }
            let flow_idx = alloc_flows.len();
            for &ei in &edge_indices {
                alloc_edges[ei].flow_indices.push(flow_idx);
            }
            alloc_flows.push(AllocFlow {
                job_index: None,
                broadcast_index: Some(bi),
                receive_index: Some(ri),
                ceiling: r_max,
                edge_indices,
                rate: 0.0,
                saturated: false,
            });
            flow_first_hop.push((endpoints[src_i].id, first_tx));
        }
    }

    if alloc_flows.is_empty() {
        return BTreeMap::new();
    }

    allocate(&mut alloc_flows, &mut alloc_edges);

    let mut originating: BTreeMap<VesselId, BTreeSet<PartId>> = BTreeMap::new();
    for (flow, &(src_ep, tx_part)) in alloc_flows.iter().zip(&flow_first_hop) {
        if flow.rate > 0.0 {
            if let (EndpointId::Vessel(vid), Some(pid)) = (src_ep, tx_part) {
                originating.entry(vid).or_default().insert(pid);
            }
        }
        if let Some(ji) = flow.job_index {
            if let CommsJob::Packet { allocated_rate_bps, .. } = &mut jobs[ji] {
                *allocated_rate_bps = flow.rate;
            }
        }
    }
    for &bi in &active_broadcasts {
        let total: f64 = alloc_flows.iter().filter(|f| f.broadcast_index == Some(bi)).map(|f| f.rate).sum();
        if let CommsJob::Broadcast { allocated_rate_bps, .. } = &mut jobs[bi] {
            *allocated_rate_bps = total;
        }
    }
    for &ri in &active_receives {
        let total: f64 = alloc_flows.iter().filter(|f| f.receive_index == Some(ri)).map(|f| f.rate).sum();
        if let CommsJob::Receive { allocated_rate_bps, .. } = &mut jobs[ri] {
            *allocated_rate_bps = total;
        }
    }

    originating
}
